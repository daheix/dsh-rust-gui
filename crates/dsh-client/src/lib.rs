//! dsh-client — dsh 0.3 网关客户端（HTTP 网关 + remote.mux WS 流）。
//!
//! 安全：cookie 存内存 cookie store；日志不含 secret。

use dsh_protocol::{client_request, follow_open_payload, MuxClientFrame, MuxServerFrame};
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ClientError {
    #[error("transport: {0}")]
    Transport(String),
    #[error("bridge: {0}")]
    Bridge(String),
    #[error("auth (401)：cookie 失效，需重新领取")]
    Auth,
    #[error("protocol: {0}")]
    Protocol(String),
    #[error("{code}: {message}")]
    Gateway { code: String, message: String },
    #[error("timeout")]
    Timeout,
}

/// dsh 网关客户端（HTTP 单请求 + mux 流）。
///
/// cookie 自实现（reqwest `cookies` feature 0.12.28 有请求挂死 bug；自管可控）：
/// `bootstrap()` 的 `set-cookie` 存内存，后续请求带 `cookie` 头。
pub struct DshGatewayClient {
    http: reqwest::Client,
    base_url: String,
    cookie: std::sync::Mutex<String>,
}

impl DshGatewayClient {
    /// 从 base_url 构造（如 `http://192.168.254.193:3080`）。
    #[must_use]
    pub fn new(base_url: &str) -> Self {
        let http = reqwest::Client::builder()
            // 不自动跟随重定向：dsh 免 token 是 303+set-cookie 两跳，自行管理以捕获中间响应头
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .expect("reqwest client build");
        Self {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            cookie: std::sync::Mutex::new(String::new()),
        }
    }

    /// 引导：GET 首页领取会话 Cookie（dsh web 免 token 机制 = 303+set-cookie，二次访问放行）。
    ///
    /// # Errors
    /// 传输错误。
    /// 当前 cookie（mux 流客户端构造用；内存 store，日志不含 secret）。
    #[must_use]
    pub fn cookie_header(&self) -> Option<String> {
        let c = self.cookie.lock().ok()?;
        let s = c.trim();
        if s.is_empty() { None } else { Some(s.to_string()) }
    }

    pub async fn bootstrap(&self) -> Result<(), ClientError> {
        // 第一跳：303 + set-cookie（LAN 免 token 入口）
        let first = self
            .http
            .get(format!("{}/", self.base_url))
            .send()
            .await
            .map_err(|e| ClientError::Transport(e.to_string()))?;
        self.capture_cookie(&first);
        if std::env::var("DSH_DEBUG").is_ok() {
            let sc: Vec<String> = first
                .headers()
                .get_all(reqwest::header::SET_COOKIE)
                .iter()
                .map(|h| format!("{h:?}"))
                .collect();
            eprintln!("[boot] first={} set-cookie={sc:?}", first.status());
        }
        if first.status().is_server_error() {
            return Err(ClientError::Transport(format!(
                "bootstrap HTTP {}",
                first.status()
            )));
        }
        // 第二跳：带 cookie 再访问，确认 authority 会话生效（200 或继续 303→再抓一次）
        let second = self
            .with_cookie(self.http.get(format!("{}/", self.base_url)))
            .send()
            .await
            .map_err(|e| ClientError::Transport(e.to_string()))?;
        self.capture_cookie(&second);
        if std::env::var("DSH_DEBUG").is_ok() {
            let sc: Vec<String> = second
                .headers()
                .get_all(reqwest::header::SET_COOKIE)
                .iter()
                .map(|h| format!("{h:?}"))
                .collect();
            eprintln!("[boot] second={} set-cookie={sc:?}", second.status());
        }
        Ok(())
    }

    /// 当前持有的会话 Cookie（mux 握手用；空串=未引导）。
    pub fn current_cookie(&self) -> String {
        self.cookie.lock().map(|c| c.clone()).unwrap_or_default()
    }

    /// 从响应头提取 `set-cookie`（取 name=value 对，忽略属性）存入内存。
    fn capture_cookie(&self, resp: &reqwest::Response) {
        if let Some(v) = resp.headers().get(reqwest::header::SET_COOKIE) {
            if let Ok(s) = v.to_str() {
                let pair = s.split(';').next().unwrap_or("").trim();
                if !pair.is_empty() {
                    if let Ok(mut ck) = self.cookie.lock() {
                        ck.clear();
                        ck.push_str(pair);
                    }
                }
            }
        }
    }

    /// 附上已持有的会话 Cookie（若有）。
    fn with_cookie(&self, mut req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Ok(ck) = self.cookie.lock() {
            if !ck.is_empty() {
                req = req.header("cookie", ck.clone());
            }
        }
        req
    }

    /// 一次 unary 网关调用（自动按方法表包 args；跟随 cookie）。
    ///
    /// # Errors
    /// 传输/鉴权/协议/网关错误以 [`ClientError`] 返回。
    pub async fn call(
        &self,
        method: &str,
        business: serde_json::Value,
    ) -> Result<serde_json::Value, ClientError> {
        let req = client_request(&format!("rpc-{}", uuid_like()), method, business)
            .ok_or_else(|| ClientError::Protocol(format!("unknown method: {method}")))?;
        let resp = self
            .with_cookie(
                self.http
                    .post(format!("{}/api/{}", self.base_url, req.method)),
            )
            .json(&req)
            .send()
            .await
            .map_err(|e| ClientError::Bridge(format!("{e:?}")))?;
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            return Err(ClientError::Auth);
        }
        if !resp.status().is_success() {
            return Err(ClientError::Transport(format!("HTTP {}", resp.status())));
        }
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| ClientError::Protocol(e.to_string()))?;
        let result = body
            .get("result")
            .ok_or_else(|| ClientError::Protocol("missing result".into()))?;
        if result.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
            let code = result
                .pointer("/error/code")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            let message = result
                .pointer("/error/message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string();
            return Err(ClientError::Gateway { code, message });
        }
        Ok(result
            .get("value")
            .cloned()
            .unwrap_or(serde_json::Value::Null))
    }

    /// session/list（会话清单，含 running 标记）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn session_list(&self) -> Result<serde_json::Value, ClientError> {
        self.call("session.list", serde_json::json!({})).await
    }

    /// session/prompt（发送消息；0.3 wire 必填 mode+requestId+content）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn session_prompt(
        &self,
        session_id: &str,
        text: &str,
        mode: &str,
    ) -> Result<serde_json::Value, ClientError> {
        self.call(
            "session.prompt",
            serde_json::json!({
                "sessionId": session_id,
                "mode": mode,
                "requestId": format!("req-{}", uuid_like()),
                "content": [{ "type": "text", "text": text }]
            }),
        )
        .await
    }

    /// session/cancel（取消当前回合）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn session_cancel(&self, session_id: &str) -> Result<serde_json::Value, ClientError> {
        self.call(
            "session.cancel",
            serde_json::json!({
                "sessionId": session_id,
                "requestId": format!("req-{}", uuid_like())
            }),
        )
        .await
    }

    /// session/events（unary 分页读历史基线）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn session_events_page(
        &self,
        session_id: &str,
        max_messages: u64,
    ) -> Result<serde_json::Value, ClientError> {
        self.call(
            "session.events",
            serde_json::json!({
                "address": { "kind": "session", "sessionId": session_id },
                "maxMessages": max_messages
            }),
        )
        .await
    }

    /// goals 家族（扁平 descriptor：agentId 为主键）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn goals_edit(
        &self,
        agent_id: &str,
        goal_id: &str,
        revision: u64,
        objective: Option<&str>,
        max_goal_rounds: Option<u64>,
    ) -> Result<serde_json::Value, ClientError> {
        let mut patch = serde_json::Map::new();
        if let Some(o) = objective {
            patch.insert("objective".into(), serde_json::Value::String(o.to_string()));
        }
        if let Some(r) = max_goal_rounds {
            patch.insert("maxGoalRounds".into(), serde_json::Value::Number(r.into()));
        }
        self.call(
            "goals.edit",
            serde_json::json!({
                "agentId": agent_id,
                "ref": { "id": goal_id, "revision": revision },
                "request": patch
            }),
        )
        .await
    }

    /// goals/pause。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn goals_pause(&self, agent_id: &str, goal_id: &str, revision: u64) -> Result<serde_json::Value, ClientError> {
        self.call("goals.pause", serde_json::json!({ "agentId": agent_id, "ref": {"id": goal_id, "revision": revision} }))
            .await
    }

    /// goals/resume。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn goals_resume(&self, agent_id: &str, goal_id: &str, revision: u64) -> Result<serde_json::Value, ClientError> {
        self.call("goals.resume", serde_json::json!({ "agentId": agent_id, "ref": {"id": goal_id, "revision": revision} }))
            .await
    }

    /// goals/clear。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn goals_clear(&self, agent_id: &str, goal_id: &str, revision: u64) -> Result<serde_json::Value, ClientError> {
        self.call("goals.clear", serde_json::json!({ "agentId": agent_id, "ref": {"id": goal_id, "revision": revision} }))
            .await
    }

    /// session/fork（派生子会话）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn session_fork(&self, session_id: &str) -> Result<serde_json::Value, ClientError> {
        self.call(
            "session.fork",
            serde_json::json!({ "sessionId": session_id }),
        )
        .await
    }

    /// session/rename。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn session_rename(
        &self,
        session_id: &str,
        title: &str,
    ) -> Result<serde_json::Value, ClientError> {
        self.call(
            "session.rename",
            serde_json::json!({ "sessionId": session_id, "title": title }),
        )
        .await
    }

    /// session/search。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn session_search(&self, query: &str) -> Result<serde_json::Value, ClientError> {
        self.call("session.search", serde_json::json!({ "query": query }))
            .await
    }

    /// workspace/list。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn skills_list(&self) -> Result<serde_json::Value, ClientError> {
        self.call("skills.list", serde_json::json!({})).await
    }

    /// workspace/create（新建工作区）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn workspace_create(&self, name: &str) -> Result<serde_json::Value, ClientError> {
        self.call("workspace.create", serde_json::json!({ "name": name })).await
    }

    /// 审批应答（HTTP unary）：outcome 为 allowed-once / rejected。
    /// wire：POST /api/$events/result，args={clientId, eventId, outcome:{kind:"result", value}}。
    ///
    /// # Errors
    /// 传输/网关错误。
    pub async fn remote_event_result(
        &self,
        client_id: &str,
        event_id: &str,
        outcome_value: &str,
    ) -> Result<serde_json::Value, ClientError> {
        // $events/result 是 gateway-internal unary：POST typert envelope（method=端点名）
        let req = serde_json::json!({
            "type": "client-request",
            "rpcId": format!("rpc-{}", uuid_like()),
            "method": "$events/result",
            "payload": { "args": {
                "clientId": client_id,
                "eventId": event_id,
                "outcome": { "kind": "result", "value": outcome_value }
            }}
        });
        let resp = self
            .with_cookie(
                self.http
                    .post(format!("{}/api/$events/result", self.base_url)),
            )
            .json(&req)
            .send()
            .await
            .map_err(|e| ClientError::Bridge(format!("{e:?}")))?;
        let v: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| ClientError::Bridge(format!("{e:?}")))?;
        Ok(v)
    }

    /// workspace/archiveSession（归档会话）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn workspace_archive_session(&self, session_id: &str) -> Result<serde_json::Value, ClientError> {
        self.call("workspace.archiveSession", serde_json::json!({ "sessionId": session_id })).await
    }

    /// workspace/pinSession（置顶会话）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn workspace_pin_session(&self, session_id: &str) -> Result<serde_json::Value, ClientError> {
        self.call("workspace.pinSession", serde_json::json!({ "sessionId": session_id })).await
    }

    /// skills/load（加载技能）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn skills_load(&self, name: &str) -> Result<serde_json::Value, ClientError> {
        self.call("skills.load", serde_json::json!({ "name": name })).await
    }

    /// skills/unload。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn skills_unload(&self, name: &str) -> Result<serde_json::Value, ClientError> {
        self.call("skills.unload", serde_json::json!({ "name": name })).await
    }

    /// job/kill（终止任务）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn job_kill(&self, job_id: &str) -> Result<serde_json::Value, ClientError> {
        self.call("job.kill", serde_json::json!({ "jobId": job_id })).await
    }

    /// goals/get（当前会话 goal；扁平 descriptor）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn job_list(&self) -> Result<serde_json::Value, ClientError> {
        self.call("job/list", serde_json::json!({})).await
    }

    /// goals/get（当前会话 goal；扁平 descriptor）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn goals_get(&self, agent_id: &str) -> Result<serde_json::Value, ClientError> {
        self.call("goals.get", serde_json::json!({ "agentId": agent_id }))
            .await
    }

    /// session/create（cwd/agentPreset/sessionId）。
    ///
    /// # Errors
    /// 见 [`ClientError`]。
    pub async fn session_create(
        &self,
        cwd: &str,
        agent_preset: &str,
    ) -> Result<serde_json::Value, ClientError> {
        self.call(
            "session.create",
            serde_json::json!({ "cwd": cwd, "agentPreset": agent_preset }),
        )
        .await
    }
}

/// 简易 rpc-id（无随机依赖：纳秒计数足够用于请求/响应配对）。
fn uuid_like() -> u128 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// mux 流客户端（remote.mux，0.3 流载体）。
pub struct MuxStreamClient {
    pub base_url: String,
    pub cookie: Option<String>,
}

use futures_util::{SinkExt, StreamExt};

impl MuxStreamClient {
    #[must_use]
    pub fn new(base_url: &str, cookie: Option<String>) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            cookie,
        }
    }

    fn ws_url(&self) -> String {
        format!(
            "{}{}",
            self.base_url
                .replace("http://", "ws://")
                .replace("https://", "wss://"),
            REMOTE_MUX_PATH
        )
    }

    fn handshake_request(
        &self,
    ) -> Result<tokio_tungstenite::tungstenite::http::Request<()>, ClientError> {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        // IntoClientRequest 从 uri 推导 Host/Upgrade/Key 标准头（避免手动 host 头重复）
        let mut req = self
            .ws_url()
            .into_client_request()
            .map_err(|e| ClientError::Protocol(e.to_string()))?;
        let headers = req.headers_mut();
        // IntoClientRequest 已自动生成 Upgrade/Key/Version 标准头；仅追加 cookie
        if let Some(ck) = &self.cookie {
            headers.insert(
                "cookie",
                ck.parse()
                    .map_err(|_| ClientError::Protocol("bad cookie".into()))?,
            );
        }
        Ok(req)
    }

    /// 连接 mux 并打开 `session/follow` 流（snapshot 基线 + assistant-stream + 事件增量）。
    ///
    /// 每个服务端 item 的 `value` 交给 `on_frame`；shutdown 变 true 时发 cancel 并退出。
    ///
    /// # Errors
    /// 传输/握手/协议错误。
    pub async fn follow_session<F>(
        &self,
        session_id: &str,
        mut on_frame: F,
        mut shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> Result<(), ClientError>
    where
        F: FnMut(serde_json::Value) + Send,
    {
        use tokio_tungstenite::tungstenite::Message;

        let req = self.handshake_request()?;
        let (ws, resp) = tokio_tungstenite::connect_async(req)
            .await
            .map_err(|e| ClientError::Transport(format!("connect: {e}")))?;
        tracing::debug!("mux connected, status={}", resp.status());
        if resp.status() == tokio_tungstenite::tungstenite::http::StatusCode::UNAUTHORIZED {
            return Err(ClientError::Auth);
        }
        let (mut tx, mut rx) = ws.split();
        tracing::debug!("mux split ok, sending open frame");

        let stream_id = format!("s-tui-{}", uuid_like());
        let open = MuxClientFrame::Open {
            stream_id: stream_id.clone(),
            endpoint: "session/follow".into(),
            payload: follow_open_payload(session_id, true),
        };
        tx.send(Message::Text(
            serde_json::to_string(&open).map_err(|e| ClientError::Protocol(e.to_string()))?,
        ))
        .await
        .map_err(|e| ClientError::Transport(format!("send open: {e}")))?;
        tracing::debug!("mux open frame sent");

        loop {
            tokio::select! {
                _ = shutdown.changed() => {
                    let cancel = MuxClientFrame::Cancel { stream_id: stream_id.clone() };
                    if let Ok(text) = serde_json::to_string(&cancel) {
                        let _ = tx.send(Message::Text(text)).await;
                    }
                    return Ok(());
                }
                frame = rx.next() => {
                    let Some(msg) = frame else { return Err(ClientError::Transport("mux closed".into())); };
                    match msg.map_err(|e| ClientError::Transport(e.to_string()))? {
                        Message::Text(text) => {
                            let parsed: serde_json::Value = serde_json::from_str(&text)
                                .map_err(|e| ClientError::Protocol(e.to_string()))?;
                            match serde_json::from_value::<MuxServerFrame>(parsed.clone()) {
                                Ok(MuxServerFrame::Item { value, .. }) => on_frame(value),
                                Ok(MuxServerFrame::Error { error, .. }) => {
                                    return Err(ClientError::Gateway { code: error.code, message: error.message });
                                }
                                Err(e) => tracing::debug!("mux frame parse (non-mux frame?): {e}"),
                            }
                        }
                        Message::Ping(p) => { let _ = tx.send(Message::Pong(p)).await; }
                        Message::Close(_) => return Ok(()),
                        _ => {}
                    }
                }
            }
        }
    }
    /// workspace/follow mux 流（0.3 stream 载体）：baseline + 增量帧交 `on_frame`。
    /// 首帧即完整 Workspace 树快照 `{type:"baseline", value:{items, archivedSessionIds, pinnedSessionIds}}`。
    ///
    /// # Errors
    /// 传输/握手/协议错误。
    pub async fn workspace_follow_baseline<F>(
        &self,
        mut on_frame: F,
        mut shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> Result<(), ClientError>
    where
        F: FnMut(serde_json::Value) + Send,
    {
        use tokio_tungstenite::tungstenite::Message;

        let req = self.handshake_request()?;
        let (ws, resp) = tokio_tungstenite::connect_async(req)
            .await
            .map_err(|e| ClientError::Transport(format!("connect: {e}")))?;
        if resp.status() == tokio_tungstenite::tungstenite::http::StatusCode::UNAUTHORIZED {
            return Err(ClientError::Auth);
        }
        let (mut tx, mut rx) = ws.split();

        let stream_id = format!("s-ws-{}", uuid_like());
        let open = MuxClientFrame::Open {
            stream_id: stream_id.clone(),
            endpoint: "workspace/follow".into(),
            payload: dsh_protocol::workspace_follow_open_payload(),
        };
        tx.send(Message::Text(
            serde_json::to_string(&open).map_err(|e| ClientError::Protocol(e.to_string()))?,
        ))
        .await
        .map_err(|e| ClientError::Transport(format!("send open: {e}")))?;

        loop {
            tokio::select! {
                _ = shutdown.changed() => {
                    let cancel = MuxClientFrame::Cancel { stream_id: stream_id.clone() };
                    if let Ok(text) = serde_json::to_string(&cancel) {
                        let _ = tx.send(Message::Text(text)).await;
                    }
                    return Ok(());
                }
                frame = rx.next() => {
                    let Some(msg) = frame else { return Err(ClientError::Transport("mux closed".into())); };
                    match msg.map_err(|e| ClientError::Transport(e.to_string()))? {
                        Message::Text(text) => {
                            let parsed: serde_json::Value = serde_json::from_str(&text)
                                .map_err(|e| ClientError::Protocol(e.to_string()))?;
                            match serde_json::from_value::<MuxServerFrame>(parsed.clone()) {
                                Ok(MuxServerFrame::Item { value, .. }) => on_frame(value),
                                Ok(_) => {}
                                Err(_) => {
                                    // 非 mux 帧（如 server-response 错误）也交给回调观察
                                    on_frame(parsed);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// $events mux 流（审批/提问等 server→client waterfall 事件）。
    /// 首帧 `{type:"ready", clientId, host}` → `on_ready`；后续
    /// `{type:"waterfall", event, eventId, agentId, request}` → `on_waterfall`。
    ///
    /// # Errors
    /// 传输/握手错误。
    pub async fn events_follow<F, G>(
        &self,
        mut on_ready: G,
        mut on_waterfall: F,
        mut shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> Result<(), ClientError>
    where
        F: FnMut(&str, &str, &str, &serde_json::Value) + Send,
        G: FnMut(&str) + Send,
    {
        use tokio_tungstenite::tungstenite::Message;

        let req = self.handshake_request()?;
        let (ws, resp) = tokio_tungstenite::connect_async(req)
            .await
            .map_err(|e| ClientError::Transport(format!("connect: {e}")))?;
        if resp.status() == tokio_tungstenite::tungstenite::http::StatusCode::UNAUTHORIZED {
            return Err(ClientError::Auth);
        }
        let (mut tx, mut rx) = ws.split();
        let stream_id = format!("s-ev-{}", uuid_like());
        let open = MuxClientFrame::Open {
            stream_id: stream_id.clone(),
            endpoint: "$events".into(),
            payload: dsh_protocol::RequestPayload {
                args: serde_json::json!({}),
            },
        };
        tx.send(Message::Text(
            serde_json::to_string(&open).map_err(|e| ClientError::Protocol(e.to_string()))?,
        ))
        .await
        .map_err(|e| ClientError::Transport(format!("send open: {e}")))?;

        loop {
            tokio::select! {
                _ = shutdown.changed() => {
                    let cancel = MuxClientFrame::Cancel { stream_id: stream_id.clone() };
                    if let Ok(text) = serde_json::to_string(&cancel) {
                        let _ = tx.send(Message::Text(text)).await;
                    }
                    return Ok(());
                }
                frame = rx.next() => {
                    let Some(msg) = frame else { return Err(ClientError::Transport("mux closed".into())); };
                    match msg.map_err(|e| ClientError::Transport(e.to_string()))? {
                        Message::Text(text) => {
                            let parsed: serde_json::Value = serde_json::from_str(&text)
                                .map_err(|e| ClientError::Protocol(e.to_string()))?;
                            match parsed.get("type").and_then(serde_json::Value::as_str).unwrap_or("") {
                                "ready" => {
                                    if let Some(id) = parsed.get("clientId").and_then(serde_json::Value::as_str) {
                                        on_ready(id);
                                    }
                                }
                                "waterfall" => {
                                    let event = parsed.get("event").and_then(serde_json::Value::as_str).unwrap_or("");
                                    let event_id = parsed.get("eventId").and_then(serde_json::Value::as_str).unwrap_or("");
                                    let agent_id = parsed.get("agentId").and_then(serde_json::Value::as_str).unwrap_or("");
                                    let empty = serde_json::Value::Object(Default::default());
                                    let request = parsed.get("request").unwrap_or(&empty);
                                    if !event.is_empty() && !event_id.is_empty() {
                                        on_waterfall(event, event_id, agent_id, request);
                                    }
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

}

const REMOTE_MUX_PATH: &str = "/api/remote.mux";
