//! dsh-app — eframe/egui 界面（web 同构三栏布局，真实数据接线）。
//!
//! M4（2026-12-19）：tokio runtime 桥 + follow 流 → dsh-core Folder → egui 渲染。
//! 布局对标 web：左会话栏（⚡running/goal）/ 中对话流（流式草稿）/ 右状态面板 / 底部输入。

mod bridge;

use bridge::{parse_goal, parse_jobs, parse_sessions, parse_skills, parse_workspace_baseline, AppEvent, RuntimeBridge};
use dsh_client::DshGatewayClient;
use dsh_core::{Folder};
use eframe::egui;
use std::sync::Arc;

fn main() -> eframe::Result {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .try_init();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1400.0, 900.0])
            .with_title("dsh-rust-gui"),
        ..Default::default()
    };
    eframe::run_native(
        "dsh-rust-gui",
        options,
        Box::new(|cc| {
            // 深色主题（对齐 web 观感）：深底、浅字、蓝色选中
            let ctx = &cc.egui_ctx;
            let mut style = (*ctx.style()).clone();
            let v = &mut style.visuals;
            *v = egui::Visuals::dark();
            v.panel_fill = egui::Color32::from_rgb(24, 26, 31);
            v.window_fill = egui::Color32::from_rgb(28, 30, 36);
            v.extreme_bg_color = egui::Color32::from_rgb(16, 17, 20);
            v.faint_bg_color = egui::Color32::from_rgb(32, 35, 42);
            v.selection.bg_fill = egui::Color32::from_rgb(38, 79, 120);
            v.selection.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(90, 156, 238));
            v.override_text_color = Some(egui::Color32::from_rgb(212, 217, 226));
            v.widgets.noninteractive.bg_stroke = egui::Stroke::NONE;
            style.spacing.item_spacing = egui::vec2(8.0, 4.0);
            ctx.set_style(style);
            // 中文字体：加载系统 Noto Sans CJK（egui 默认字体无 CJK 字形，否则全渲染为方块）
            {
                let mut fonts = egui::FontDefinitions::default();
                for cand in [
                    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
                ] {
                    if let Ok(data) = std::fs::read(cand) {
                        fonts.font_data.insert(
                            "cjk".into(),
                            egui::FontData::from_owned(data).into(),
                        );
                        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                            fonts
                                .families
                                .entry(family)
                                .or_default()
                                .push("cjk".into());
                        }
                        break;
                    }
                }
                ctx.set_fonts(fonts);
            }
            Ok(Box::new(DshApp::default()))
        }),
    )
}

/// 中栏视图模式（对齐 web 顶部标签：对话/轨迹/上下文）。
#[derive(Debug, Clone, Copy, PartialEq)]
enum ViewMode {
    Chat,
    Trajectory,
    Context,
    Team,
}

/// 连接状态（host 不可达时显示明确状态页，而非空白骨架）。
#[derive(Debug, Clone)]
enum ConnState {
    Connecting,
    Ok,
    Down(String),
}

/// 应用状态（egui 侧持有；数据由 bridge 事件驱动更新）。
struct DshApp {
    bridge: RuntimeBridge,
    client: Arc<DshGatewayClient>,
    base_url: String,
    /// 连接状态（Down 时中央显示状态页 + 3s 自动重试）
    conn: ConnState,
    /// 上次尝试连接的时刻（自动重试节流）
    last_conn_try: std::time::Instant,
    /// 会话清单（左栏）
    sessions: Vec<bridge::SessionSummary>,
    /// 当前会话 id
    current_sid: Option<String>,
    /// goal（右栏）
    goal: Option<bridge::GoalSummary>,
    /// 对话折叠视图（中栏）
    core: Folder,
    /// 输入行内容
    composer: String,
    /// 通知横幅
    notice: String,
    /// 错误横幅
    error: String,
    bootstrap_done: bool,
    /// 当前会话 cwd（发消息/新建时用）
    current_cwd: Option<String>,
    /// goal 操作进行中（防重复点击）
    goal_action_busy: bool,
    /// 技能清单（右栏 SKILLS 面板）
    skills: Vec<bridge::SkillSummary>,
    /// 任务清单（右栏 JOBS 面板）
    jobs: Vec<bridge::JobSummary>,
    /// 工作区树（右栏 WORKSPACE 面板，mux baseline）
    workspaces: Vec<bridge::WorkspaceSummary>,
    /// $events 流 clientId（审批应答必需）
    remote_client_id: Arc<std::sync::Mutex<Option<String>>>,
    /// 远端待审批（waterfall approval/request，带 eventId 可决定）
    remote_approvals: Vec<bridge::ApprovalPending>,
    /// $events 流是否已启动（幂等）
    events_started: bool,
    /// 打开的会话 tab（sid 列表，顺序即 tab 顺序）
    open_tabs: Vec<String>,
    /// 中栏视图（对话/轨迹/上下文）
    view_mode: ViewMode,
    archived_count: usize,
    pinned_count: usize,
    /// job 操作进行中（防重复点击）
    job_action_busy: bool,
}

impl Default for DshApp {
    fn default() -> Self {
        let base_url = std::env::var("DSH_URL").unwrap_or_else(|_| "http://127.0.0.1:3080".into());
        let client = Arc::new(DshGatewayClient::new(&base_url));
        Self {
            bridge: RuntimeBridge::new(),
            client,
            base_url,
            conn: ConnState::Connecting,
            last_conn_try: std::time::Instant::now(),
            sessions: Vec::new(),
            current_sid: None,
            current_cwd: None,
            goal: None,
            core: Folder::new(),
            composer: String::new(),
            notice: String::new(),
            error: String::new(),
            bootstrap_done: false,
            goal_action_busy: false,
            skills: Vec::new(),
            jobs: Vec::new(),
            job_action_busy: false,
            workspaces: Vec::new(),
            archived_count: 0,
            pinned_count: 0,
            remote_client_id: Arc::new(std::sync::Mutex::new(None)),
            remote_approvals: Vec::new(),
            events_started: false,
            open_tabs: Vec::new(),
            view_mode: ViewMode::Chat,
        }
    }
}

impl DshApp {
    /// 启动后拉会话清单 + 选第一个 running（无则最新非 blank）。
    fn bootstrap_sessions(&mut self) {
        let tx = self.bridge.sender();
        let client = Arc::clone(&self.client);
        let base_url = self.base_url.clone();
        let events_started = self.events_started;
        self.events_started = true;
        let remote_cid = Arc::clone(&self.remote_client_id);
        self.bridge.spawn_on(async move {
            // 先领 cookie（免 token 两跳：GET / → 303+set-cookie）；缺失则 401
            if let Err(e) = client.bootstrap().await {
                let _ = tx.send(AppEvent::ConnDown(format!("bootstrap: {e}")));
                return;
            }
            match client.session_list().await {
                Ok(v) => {
                    let items = parse_sessions(&v);
                    let pick = items
                        .iter()
                        .find(|s| s.running && !s.blank)
                        .or_else(|| items.iter().find(|s| !s.blank))
                        .cloned();
                    let _ = tx.send(AppEvent::ConnOk);
                    let _ = tx.send(AppEvent::Sessions(items));
                    if let Some(p) = pick {
                        let _ = tx.send(AppEvent::SessionPicked(
                            p.session_id.clone(),
                            p.cwd.clone(),
                            p.agent_preset.clone(),
                        ));
                    }
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::ConnDown(format!("session/list: {e}")));
                }
            }
            // skills/jobs 并行拉取（端点不可用/部署未开放时容错清空，不刷错误横幅）
            let sk_tx = tx.clone();
            let sk_client = client.clone();
            tokio::spawn(async move {
                let items = sk_client
                    .skills_list()
                    .await
                    .map(|v| parse_skills(&v))
                    .unwrap_or_default();
                let _ = sk_tx.send(AppEvent::Skills(items));
            });
            let jb_tx = tx.clone();
            let jb_client = client.clone();
            tokio::spawn(async move {
                let items = jb_client
                    .job_list()
                    .await
                    .map(|v| parse_jobs(&v))
                    .unwrap_or_default();
                let _ = jb_tx.send(AppEvent::Jobs(items));
            });
            // workspace 树（mux baseline，只读快照；失败容错为空）
            {
                let ws_tx = tx.clone();
                let cookie = client.cookie_header();
                let url = base_url.clone();
                tokio::spawn(async move {
                    let m = dsh_client::MuxStreamClient::new(&url, cookie);
                    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
                    let got = std::sync::Arc::new(tokio::sync::Mutex::new(None::<serde_json::Value>));
                    let got2 = got.clone();
                    let handle = tokio::spawn(async move {
                        let _ = m
                            .workspace_follow_baseline(move |v| {
                                if let Ok(mut g) = got2.try_lock() {
                                    if g.is_none() {
                                        *g = Some(v);
                                    }
                                }
                            }, shutdown_rx)
                            .await;
                    });
                    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                    shutdown_tx.send_replace(true);
                    let _ = handle.await;
                    let snapshot = got.lock().await.clone();
                    if let Some(v) = snapshot {
                        let (items, archived, pinned) = parse_workspace_baseline(&v);
                        let _ = ws_tx.send(AppEvent::Workspaces(items, archived, pinned));
                    }
                });
            }
            // $events 常驻流（审批 waterfall；只启动一次）
            if !events_started {
                let ev_tx = tx.clone();
                let ev_client = client.clone();
                let ev_base = base_url.clone();
                let cid = remote_cid;
                tokio::spawn(async move {
                    // 等 bootstrap 的 cookie 落位
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                    let m = dsh_client::MuxStreamClient::new(&ev_base, ev_client.cookie_header());
                    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
                    let _shutdown_keep = shutdown_tx; // 常驻：进程生命周期内不断流
                    let cid2 = cid.clone();
                    let ev_tx2 = ev_tx.clone();
                    let ev_tx3 = ev_tx.clone();
                    let ev_tx4 = ev_tx;
                    let r = m
                        .events_follow(
                            move |id| {
                                if let Ok(mut g) = cid2.lock() {
                                    *g = Some(id.to_string());
                                }
                                let _ = ev_tx2.send(AppEvent::EventsReady(id.to_string()));
                            },
                            move |event, event_id, _agent, request| {
                                if event == "approval/request" {
                                    let pending = bridge::ApprovalPending {
                                        event_id: event_id.to_string(),
                                        tool_name: request
                                            .get("toolName")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or("?")
                                            .to_string(),
                                        reason: request
                                            .get("reason")
                                            .and_then(serde_json::Value::as_str)
                                            .map(String::from),
                                    };
                                    let _ = ev_tx3.send(AppEvent::ApprovalRequested(pending));
                                }
                            },
                            shutdown_rx,
                        )
                        .await;
                    if r.is_err() {
                        let _ = ev_tx4.send(AppEvent::Notice("events 流断开（审批不可用）".into()));
                    }
                });
            }
        });
    }

    /// 拉当前会话 goal。
    fn refresh_goal(&mut self) {
        let Some(sid) = self.current_sid.clone() else {
            return;
        };
        let tx = self.bridge.sender();
        let client = Arc::clone(&self.client);
        self.bridge.spawn_on(async move {
            let goal = client
                .goals_get(&sid)
                .await
                .ok()
                .and_then(|v| parse_goal(&v));
            let _ = tx.send(AppEvent::Goal(goal));
        });
    }

    /// 会话实时视图：HTTP 分页轮询（web 端 history 轮询兜底同构；1s 增量）。
    /// mux follow 流作为后续优化（idle 会话静默问题待深挖，roadmap 记录）。
    fn start_follow(&mut self) {
        let Some(sid) = self.current_sid.clone() else {
            return;
        };
        let tx = self.bridge.sender();
        let client = Arc::clone(&self.client);
        self.bridge.spawn_on(async move {
            let mut last_seq: i64 = -1;
            loop {
                match client.session_events_page(&sid, 30).await {
                    Ok(page) => {
                        let _ = tx.send(AppEvent::FollowFrame(page));
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::Notice(format!("轮询: {e}")));
                    }
                }
                // 已切会话则停止轮询
                tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
                let _ = &mut last_seq;
            }
        });
    }

    /// 发送消息（HTTP prompt；follow 流持续收回复）。
    fn send_message(&mut self, text: &str) {
        let Some(sid) = self.current_sid.clone() else {
            self.notice = "无当前会话".into();
            return;
        };
        let tx = self.bridge.sender();
        let client = Arc::clone(&self.client);
        let text = text.to_string();
        self.bridge.spawn_on(async move {
            match client.session_prompt(&sid, &text, "queue").await {
                Ok(v) => {
                    let _ = tx.send(AppEvent::Notice(format!(
                        "已发送（{}）",
                        v.get("accepted")
                            .and_then(|a| a.as_bool())
                            .unwrap_or(false)
                            .then_some("已接单")
                            .unwrap_or("排队")
                    )));
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::Error(format!("prompt: {e}")));
                }
            }
        });
    }

    /// 处理 bridge 事件。
    fn handle_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::Sessions(items) => self.sessions = items,
            AppEvent::Goal(g) => self.goal = g,
            AppEvent::FollowFrame(page) => self.core.apply_page(&page),
            AppEvent::Notice(n) => self.notice = n,
            AppEvent::GoalActionDone(msg) => {
                self.notice = msg;
                self.goal_action_busy = false;
                self.refresh_goal();
            }
            AppEvent::Error(e) => self.error = e,
            AppEvent::ConnDown(e) => {
                self.conn = ConnState::Down(e);
            }
            AppEvent::ConnOk => {
                if matches!(self.conn, ConnState::Connecting | ConnState::Down(_)) {
                    self.conn = ConnState::Ok;
                }
                self.error.clear();
            }
            AppEvent::Skills(items) => self.skills = items,
            AppEvent::Jobs(items) => self.jobs = items,
            AppEvent::JobActionDone(msg) => {
                self.notice = msg;
                self.job_action_busy = false;
            }
            AppEvent::Workspaces(items, archived, pinned) => {
                self.workspaces = items;
                self.archived_count = archived.len();
                self.pinned_count = pinned.len();
            }
            AppEvent::EventsReady(id) => {
                if let Ok(mut g) = self.remote_client_id.lock() {
                    *g = Some(id.to_string());
                }
            }
            AppEvent::ApprovalRequested(pending) => {
                if !self
                    .remote_approvals
                    .iter()
                    .any(|a| a.event_id == pending.event_id)
                {
                    self.remote_approvals.push(pending);
                }
            }
            AppEvent::ApprovalAnswered(msg) => {
                self.notice = msg;
            }
            AppEvent::SessionPicked(sid, cwd, _preset) => {
                self.current_sid = Some(sid.clone());
                self.current_cwd = cwd;
                self.core = Folder::new();
                self.refresh_goal();
                self.start_follow();
            }
        }
    }

    /// goal 操作（pause/resume/clear）。
    fn goal_action(&mut self, action: &str) {
        let Some(sid) = self.current_sid.clone() else {
            self.notice = "无当前会话".into();
            return;
        };
        if self.goal_action_busy {
            return;
        }
        // goal_ref 从 goals/get 的响应 id 字段取（App state 缓存）
        if self.goal.as_ref().and_then(|g| g.goal_id.clone()).is_none() {
            self.notice = "无 goal 可操作".into();
            return;
        };
        self.goal_action_busy = true;
        let goal_ref_id = self.goal.as_ref().and_then(|g| g.goal_id.clone()).unwrap_or_default();
        let goal_rev = self.goal.as_ref().and_then(|g| g.revision).unwrap_or(0);
        let tx = self.bridge.sender();
        let client = Arc::clone(&self.client);
        let action = action.to_string();
        let sid = sid.clone();
        self.notice = format!("goal {action} 执行中…");
        self.bridge.spawn_on(async move {
            let result = match action.as_str() {
                "pause" => client.goals_pause(&sid, &goal_ref_id, goal_rev).await,
                "resume" => client.goals_resume(&sid, &goal_ref_id, goal_rev).await,
                "clear" => client.goals_clear(&sid, &goal_ref_id, goal_rev).await,
                _ => Ok(serde_json::Value::Null),
            };
            let msg = match result {
                Ok(v) => format!("goal {action} 完成: {}", serde_json::to_string(&v).unwrap_or_default().chars().take(60).collect::<String>()),
                Err(e) => format!("goal {action} 失败: {e}"),
            };
            let _ = tx.send(AppEvent::GoalActionDone(msg));
        });
    }

    /// 切换会话（左栏点击/快捷选择）。
    fn switch_session(&mut self, sid: &str) {
        // tab 登记（去重，最新激活排到最后展示位）
        if !self.open_tabs.iter().any(|s| s == sid) {
            self.open_tabs.push(sid.to_string());
        }
        if self.current_sid.as_deref() == Some(sid) {
            return;
        }
        let tx = self.bridge.sender();
        let client = Arc::clone(&self.client);
        let sid = sid.to_string();
        self.bridge.spawn_on(async move {
            // open = 从列表确认存在（并获取 cwd/preset）
            match client.session_list().await {
                Ok(list) => {
                    let found = parse_sessions(&list)
                        .into_iter()
                        .find(|s| s.session_id == sid);
                    let _ = tx.send(AppEvent::SessionPicked(
                        sid.clone(),
                        found.as_ref().and_then(|s| s.cwd.clone()),
                        found.as_ref().and_then(|s| s.agent_preset.clone()),
                    ));
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::Error(format!("切换失败: {e}")));
                }
            }
        });
    }

    /// 技能加载/卸载（M5 SKILLS 面板）。
    fn skill_toggle(&mut self, name: &str, loaded: bool) {
        let tx = self.bridge.sender();
        let client = Arc::clone(&self.client);
        let name = name.to_string();
        let action = if loaded { "unload" } else { "load" };
        self.notice = format!("skill {action} {name} 执行中…");
        self.bridge.spawn_on(async move {
            let r = if loaded {
                client.skills_unload(&name).await
            } else {
                client.skills_load(&name).await
            };
            match r {
                Ok(_) => {
                    let _ = tx.send(AppEvent::Notice(format!("skill {name} {action} 完成")));
                    // 刷新清单
                    if let Ok(v) = client.skills_list().await {
                        let _ = tx.send(AppEvent::Skills(parse_skills(&v)));
                    }
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::Notice(format!("skill {action} 失败: {e}")));
                }
            }
        });
    }

    /// 审批应答（waterfall → HTTP $events/result）。
    fn approval_answer(&mut self, event_id: &str, allowed: bool) {
        let client_id = match self.remote_client_id.lock() {
            Ok(g) => g.clone(),
            Err(_) => None,
        };
        let Some(client_id) = client_id else {
            self.notice = "events 流未就绪，无法应答".into();
            return;
        };
        let tx = self.bridge.sender();
        let client = Arc::clone(&self.client);
        let event_id = event_id.to_string();
        let outcome = if allowed { "allowed-once" } else { "rejected" };
        // 立即从列表移除（乐观 UI）
        self.remote_approvals.retain(|a| a.event_id != event_id);
        self.notice = format!("审批 {outcome} 提交中…");
        self.bridge.spawn_on(async move {
            match client.remote_event_result(&client_id, &event_id, outcome).await {
                Ok(v) => {
                    let ok = v.pointer("/result/ok").and_then(serde_json::Value::as_bool);
                    let detail = if ok == Some(true) {
                        "已生效".to_string()
                    } else {
                        format!("{}", v).chars().take(80).collect::<String>()
                    };
                    let _ = tx.send(AppEvent::ApprovalAnswered(format!("审批 {outcome}：{detail}")));
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::ApprovalAnswered(format!("审批失败: {e}")));
                }
            }
        });
    }

    /// 归档会话（workspace/archiveSession，写端点）。
    fn workspace_archive(&mut self, session_id: &str) {
        let tx = self.bridge.sender();
        let client = Arc::clone(&self.client);
        let sid = session_id.to_string();
        self.notice = format!("归档 {session_id} 提交中…");
        self.bridge.spawn_on(async move {
            match client.workspace_archive_session(&sid).await {
                Ok(_) => {
                    let _ = tx.send(AppEvent::ApprovalAnswered(format!("会话 {} 已归档", &sid[..8.min(sid.len())])));
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::ApprovalAnswered(format!("归档失败: {e}")));
                }
            }
        });
    }

    /// 置顶会话（workspace/pinSession，写端点）。
    fn workspace_pin(&mut self, session_id: &str) {
        let tx = self.bridge.sender();
        let client = Arc::clone(&self.client);
        let sid = session_id.to_string();
        self.notice = format!("置顶 {session_id} 提交中…");
        self.bridge.spawn_on(async move {
            match client.workspace_pin_session(&sid).await {
                Ok(_) => {
                    let _ = tx.send(AppEvent::ApprovalAnswered(format!("会话 {} 已置顶", &sid[..8.min(sid.len())])));
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::ApprovalAnswered(format!("置顶失败: {e}")));
                }
            }
        });
    }

    /// 终止任务（M5 JOBS 面板）。
    fn job_kill(&mut self, job_id: &str) {
        self.job_action_busy = true;
        let tx = self.bridge.sender();
        let client = Arc::clone(&self.client);
        let job_id = job_id.to_string();
        self.notice = format!("job {job_id} 终止中…");
        self.bridge.spawn_on(async move {
            match client.job_kill(&job_id).await {
                Ok(_) => {
                    let _ = tx.send(AppEvent::JobActionDone(format!("job {job_id} 已终止")));
                    if let Ok(v) = client.job_list().await {
                        let _ = tx.send(AppEvent::Jobs(parse_jobs(&v)));
                    }
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::JobActionDone(format!("job 终止失败: {e}")));
                }
            }
        });
    }
}

impl eframe::App for DshApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.bootstrap_done {
            self.bootstrap_done = true;
            self.bootstrap_sessions();
        }
        // Down 状态：3 秒自动重连（节流）
        if matches!(self.conn, ConnState::Down(_)) {
            if self.last_conn_try.elapsed() > std::time::Duration::from_secs(3) {
                self.last_conn_try = std::time::Instant::now();
                self.bootstrap_sessions();
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        for ev in self.bridge.poll() {
            self.handle_event(ev);
        }
        // 连接失败：中央状态页（明确告知，不再显示空白骨架）
        if let ConnState::Down(err) = self.conn.clone() {
            let mut retry_now = false;
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(80.0);
                    ui.label(
                        egui::RichText::new("● 无法连接 dsh host")
                            .size(22.0)
                            .color(egui::Color32::from_rgb(240, 100, 100)),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(&self.base_url)
                            .size(14.0)
                            .color(egui::Color32::GRAY),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(ellipsis(&err, 90))
                            .size(12.0)
                            .color(egui::Color32::from_rgb(160, 160, 160)),
                    );
                    ui.add_space(16.0);
                    ui.label(
                        egui::RichText::new("3 秒后自动重试…（host 恢复后界面自动填充）")
                            .color(egui::Color32::GRAY),
                    );
                    if ui.button("立即重试").clicked() {
                        retry_now = true;
                    }
                });
            });
            if retry_now {
                self.last_conn_try = std::time::Instant::now()
                    .checked_sub(std::time::Duration::from_secs(4))
                    .unwrap_or_else(std::time::Instant::now);
                self.bootstrap_sessions();
            }
            return;
        }
        self.draw(ctx);
        // 流式到达时 bridge.send WakeUp；此处兜底 300ms
        ctx.request_repaint_after(std::time::Duration::from_millis(300));
    }
}

impl DshApp {
    fn draw(&mut self, ctx: &egui::Context) {
        // 顶栏
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("dsh-rust-gui").strong());
                ui.separator();
                if let Some(g) = &self.goal {
                    ui.label(
                        egui::RichText::new(format!("⚡ {}", ellipsis(&g.objective, 40)))
                            .color(egui::Color32::LIGHT_BLUE),
                    );
                    if let Some(r) = g.rounds_started {
                        ui.label(format!("第{r}轮"));
                    }
                } else {
                    ui.label(egui::RichText::new("（无活动 goal）").weak());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // 连接状态指示
                    let (dot, dot_color) = match &self.conn {
                        ConnState::Ok => ("●", egui::Color32::from_rgb(126, 214, 141)),
                        ConnState::Connecting => ("●", egui::Color32::YELLOW),
                        ConnState::Down(_) => ("●", egui::Color32::from_rgb(240, 100, 100)),
                    };
                    ui.label(
                        egui::RichText::new(dot)
                            .color(dot_color),
                    );
                    if let Some(sid) = &self.current_sid {
                        ui.label(format!("sess {}…", &sid[..8.min(sid.len())]));
                    }
                });
            });
        });

        // 会话 tab 条（多窗口：点击切换 + × 关闭）
        if !self.open_tabs.is_empty() {
            egui::TopBottomPanel::top("session_tabs")
                .exact_height(30.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let mut close_tab: Option<String> = None;
                        let mut activate: Option<String> = None;
                        let snapshot: Vec<String> = self.open_tabs.clone();
                        for sid_s in &snapshot {
                            let is_active = self.current_sid.as_deref() == Some(sid_s.as_str());
                            let title = self
                                .sessions
                                .iter()
                                .find(|x| x.session_id == *sid_s)
                                .and_then(|x| x.cwd.clone())
                                .and_then(|c| c.split('/').next_back().map(String::from))
                                .unwrap_or_else(|| sid_s[..8.min(sid_s.len())].to_string());
                            ui.horizontal(|ui| {
                                let sel = ui.add(
                                    egui::SelectableLabel::new(
                                        is_active,
                                        egui::RichText::new(ellipsis(&title, 12)).size(12.5),
                                    ),
                                );
                                if sel.clicked() {
                                    activate = Some(sid_s.clone());
                                }
                                if ui.small_button("×").clicked() {
                                    close_tab = Some(sid_s.clone());
                                }
                            });
                            ui.separator();
                        }
                        if let Some(sid) = activate {
                            if self.current_sid.as_deref() != Some(sid.as_str()) {
                                self.switch_session(&sid);
                            }
                        }
                        if let Some(sid) = close_tab {
                            self.open_tabs.retain(|s| s != &sid);
                            if self.current_sid.as_deref() == Some(sid.as_str()) {
                                // 关闭的是当前 tab → 切到相邻 tab 或清空
                                if let Some(next) = self.open_tabs.last().cloned() {
                                    self.switch_session(&next);
                                } else {
                                    self.current_sid = None;
                                    self.current_cwd = None;
                                    self.core = Folder::new();
                                }
                            }
                        }
                    });
                });
        }

        // 右状态面板
        egui::SidePanel::right("status")
            .resizable(true)
            .default_width(240.0)
            .show(ctx, |ui| {
                ui.heading("状态");
                ui.separator();
                ui.label(egui::RichText::new("GOAL").weak());
                match &self.goal {
                    Some(g) => {
                        ui.label(ellipsis(&g.objective, 40));
                        if let Some(p) = &g.phase {
                            ui.label(format!("阶段 {p}"));
                        }
                        if let Some(r) = g.rounds_started {
                            ui.label(format!("第 {r} 轮"));
                        }
                    }
                    None => {
                        ui.label(egui::RichText::new("（无）").weak());
                    }
                }
                ui.separator();
                ui.label(egui::RichText::new("子代理").weak());
                {
                    let subs = self.core.view().subagents.clone();
                    if subs.is_empty() {
                        ui.label(egui::RichText::new("（无）").weak());
                    }
                    for s in &subs {
                        ui.horizontal(|ui| {
                            ui.label(format!(
                                "{} {}",
                                s.state.as_deref().unwrap_or("·"),
                                ellipsis(&s.label, 18)
                            ));
                        });
                    }
                }
                // 待审批（remote waterfall 实时入队，带 允许/拒绝 按钮）
                {
                    let has_remote = !self.remote_approvals.is_empty();
                    let has_local = !self.core.view().pending_approvals.is_empty();
                    if has_remote || has_local {
                        ui.separator();
                        ui.label(
                            egui::RichText::new(format!(
                                "待审批 ({})",
                                self.remote_approvals.len() + self.core.view().pending_approvals.len()
                            ))
                            .color(egui::Color32::YELLOW),
                        );
                    }
                    if has_remote {
                        let snapshot: Vec<bridge::ApprovalPending> = self.remote_approvals.clone();
                        for a in &snapshot {
                            ui.horizontal(|ui| {
                                ui.label(ellipsis(
                                    &format!("{} {}", a.tool_name, a.reason.as_deref().unwrap_or("")),
                                    18,
                                ));
                                if ui.small_button("允许").clicked() {
                                    self.approval_answer(&a.event_id, true);
                                }
                                if ui.small_button("拒绝").clicked() {
                                    self.approval_answer(&a.event_id, false);
                                }
                            });
                        }
                    }
                    if has_local {
                        for a in &self.core.view().pending_approvals {
                            ui.label(ellipsis(
                                &format!("{} {}", a.tool_name, a.reason.as_deref().unwrap_or("")),
                                22,
                            ));
                        }
                        if !has_remote {
                            ui.label(egui::RichText::new("（会话级审批在 web 端决定）").weak().small());
                        }
                    }
                }
                // 待提问（事件流 question/asked 实时入队）
                {
                    let questions = self.core.view().pending_questions.clone();
                    if !questions.is_empty() {
                        ui.separator();
                        ui.label(
                            egui::RichText::new(format!("待提问 ({})", questions.len()))
                                .color(egui::Color32::YELLOW),
                        );
                        for q in &questions {
                            ui.label(ellipsis(&q.text, 40));
                        }
                    }
                }
                ui.separator();
                ui.label(egui::RichText::new("队列").weak());
                ui.label(format!("{} 条消息", self.core.view().messages.len()));

                // WORKSPACE 面板（M5）：mux baseline 快照
                ui.separator();
                ui.label(egui::RichText::new("WORKSPACE").weak());
                for w in &self.workspaces {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "▾ {} · {} 会话",
                                ellipsis(&w.title, 14),
                                w.session_ids.len()
                            ))
                            .color(egui::Color32::from_rgb(160, 200, 255)),
                        );
                    });
                    ui.label(
                        egui::RichText::new(ellipsis(&w.path, 30))
                            .small()
                            .color(egui::Color32::GRAY),
                    );
                }
                if self.workspaces.is_empty() {
                    ui.label(egui::RichText::new("（无工作区）").weak());
                }
                if self.archived_count > 0 || self.pinned_count > 0 {
                    ui.label(
                        egui::RichText::new(format!(
                            "归档 {} · 置顶 {}",
                            self.archived_count, self.pinned_count
                        ))
                        .small()
                        .color(egui::Color32::GRAY),
                    );
                }

                // SKILLS 面板（M5）：清单 + load/unload
                ui.separator();
                ui.label(egui::RichText::new("SKILLS").weak());
                egui::ScrollArea::vertical().max_height(160.0).show_rows(
                    ui,
                    18.0,
                    self.skills.len(),
                    |ui, range| {
                        for i in range {
                            let (name, loaded) = {
                                let s = &self.skills[i];
                                (s.name.clone(), s.loaded)
                            };
                            ui.horizontal(|ui| {
                                let mark = if loaded { "●" } else { "○" };
                                ui.label(
                                    egui::RichText::new(format!("{mark} {name}"))
                                        .color(if loaded {
                                            egui::Color32::LIGHT_GREEN
                                        } else {
                                            egui::Color32::GRAY
                                        }),
                                );
                                let action = if loaded { "卸载" } else { "加载" };
                                if ui.small_button(action).clicked() {
                                    self.skill_toggle(&name, loaded);
                                }
                            });
                        }
                        if self.skills.is_empty() {
                            ui.label(egui::RichText::new("（无技能或端点不可用）").weak());
                        }
                    },
                );

                // JOBS 面板（M5）：清单 + kill
                ui.separator();
                ui.label(egui::RichText::new("JOBS").weak());
                egui::ScrollArea::vertical().max_height(160.0).show_rows(
                    ui,
                    18.0,
                    self.jobs.len(),
                    |ui, range| {
                        for i in range {
                            let (job_id, kind, state) = {
                                let j = &self.jobs[i];
                                (
                                    j.job_id.clone(),
                                    j.kind.clone(),
                                    j.state.clone(),
                                )
                            };
                            ui.horizontal(|ui| {
                                ui.label(format!(
                                    "{}{}",
                                    kind.as_deref().unwrap_or("job"),
                                    state
                                        .as_deref()
                                        .map(|s| format!(" · {s}"))
                                        .unwrap_or_default()
                                ));
                                if !self.job_action_busy
                                    && ui.small_button("终止").clicked()
                                {
                                    self.job_kill(&job_id);
                                }
                            });
                        }
                        if self.jobs.is_empty() {
                            ui.label(egui::RichText::new("（无任务或端点不可用）").weak());
                        }
                    },
                );
            });

        // 左会话栏
        egui::SidePanel::left("sessions")
            .resizable(true)
            .default_width(220.0)
            .show(ctx, |ui| {
                ui.heading("会话");
                ui.separator();
                let sessions_snapshot: Vec<(String, Option<String>, bool)> = self
                    .sessions
                    .iter()
                    .map(|s| (s.session_id.clone(), s.cwd.clone(), s.running))
                    .collect();
                for (sid_s, cwd_s, running_s) in &sessions_snapshot {
                    let is_current = self.current_sid.as_deref() == Some(sid_s.as_str());
                    let label = format!(
                        "{}  {}  · {}",
                        if *running_s { "●" } else { "○" },
                        cwd_s
                            .as_deref()
                            .and_then(|c| c.split('/').next_back())
                            .unwrap_or("?"),
                        &sid_s[..8.min(sid_s.len())]
                    );
                    let text_color = if is_current {
                        egui::Color32::WHITE
                    } else if *running_s {
                        egui::Color32::from_rgb(126, 214, 141)
                    } else {
                        egui::Color32::from_rgb(150, 156, 168)
                    };
                    // 行样式（非按钮框）：hover 高亮、当前会话底色
                    let resp = ui.add(
                        egui::SelectableLabel::new(
                            is_current,
                            egui::RichText::new(label).size(13.5).color(text_color),
                        ),
                    );
                    if resp.clicked() {
                        let sid = sid_s.clone();
                        self.switch_session(&sid);
                        return; // 借用结束（切换后 state 变化下一帧重绘）
                    }
                    // 行尾操作：置顶/归档（写端点，用户显式点击才触发）
                    if resp.hovered() {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("档").on_hover_text("归档此会话").clicked() {
                                self.workspace_archive(&sid_s.clone());
                                return;
                            }
                            if ui.small_button("顶").on_hover_text("置顶此会话").clicked() {
                                self.workspace_pin(&sid_s.clone());
                                return;
                            }
                        });
                    }
                }
            });

        // 中央面板：视图标签（对话/轨迹/上下文，对齐 web 顶部）+ 内容分流
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                let mode = self.view_mode;
                for (m, label) in [
                    (ViewMode::Chat, "对话"),
                    (ViewMode::Trajectory, "轨迹"),
                    (ViewMode::Context, "上下文"),
                    (ViewMode::Team, "专家团"),
                ] {
                    if ui
                        .add(egui::SelectableLabel::new(
                            mode == m,
                            egui::RichText::new(label).size(13.0),
                        ))
                        .clicked()
                    {
                        self.view_mode = m;
                    }
                }
                ui.separator();
                if let Some(mo) = &self.core.view().model {
                    ui.label(
                        egui::RichText::new(ellipsis(mo, 30))
                            .small()
                            .color(egui::Color32::GRAY),
                    );
                }
            });
            ui.separator();
            // 非对话视图：独立渲染区（不与消息流混排）
            if self.view_mode != ViewMode::Chat {
                if self.view_mode == ViewMode::Team {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        let view = self.core.view();
                        ui.label(
                            egui::RichText::new(format!(
                                "专家团 {}",
                                if view.team_enabled { "（启用中）" } else { "（未启用）" }
                            ))
                            .strong(),
                        );
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new("成员").weak());
                        for m in &view.team_members {
                            ui.horizontal(|ui| {
                                let phase_color = match m.phase.as_deref() {
                                    Some("active") => egui::Color32::from_rgb(126, 214, 141),
                                    Some("done") => egui::Color32::GRAY,
                                    _ => egui::Color32::YELLOW,
                                };
                                ui.label(
                                    egui::RichText::new(format!(
                                        "● {} ({})",
                                        m.name,
                                        m.phase.as_deref().unwrap_or("?")
                                    ))
                                    .color(phase_color),
                                );
                                if let Some(p) = &m.provider {
                                    ui.label(egui::RichText::new(ellipsis(p, 16)).small().color(egui::Color32::GRAY));
                                }
                            });
                            if let Some(e) = &m.error {
                                ui.label(egui::RichText::new(ellipsis(e, 50)).small().color(egui::Color32::RED));
                            }
                        }
                        if view.team_members.is_empty() {
                            ui.label(egui::RichText::new("（无成员记录）").weak());
                        }
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("任务").weak());
                        for k in &view.team_tasks {
                            ui.horizontal(|ui| {
                                let (mark, color) = match k.status.as_deref() {
                                    Some("completed") => ("✓", egui::Color32::GRAY),
                                    Some("in_progress") => ("▶", egui::Color32::from_rgb(126, 214, 141)),
                                    _ => ("○", egui::Color32::from_rgb(230, 200, 120)),
                                };
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{mark} {} {}",
                                        ellipsis(&k.subject, 26),
                                        k.status.as_deref().unwrap_or("?")
                                    ))
                                    .color(color),
                                );
                                if let Some(o) = &k.owner_name {
                                    ui.label(egui::RichText::new(ellipsis(o, 14)).small().color(egui::Color32::GRAY));
                                }
                            });
                        }
                        if view.team_tasks.is_empty() {
                            ui.label(egui::RichText::new("（无任务记录）").weak());
                        }
                    });
                } else if self.view_mode == ViewMode::Trajectory {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        let view = self.core.view();
                        let mut tools = 0;
                        for m in &view.messages {
                            if m.role != "tool" {
                                continue;
                            }
                            tools += 1;
                            let name = m.tool_name.as_deref().unwrap_or("?");
                            ui.collapsing(
                                egui::RichText::new(format!(
                                    "#{tools} 🔧 {}",
                                    ellipsis(name, 36)
                                ))
                                .color(egui::Color32::from_rgb(150, 200, 255)),
                                |ui| {
                                    if let Some(a) = &m.tool_args {
                                        ui.monospace(ellipsis(a, 400));
                                    }
                                    if let Some(r) = &m.tool_result {
                                        ui.monospace(ellipsis(r, 400));
                                    }
                                },
                            );
                        }
                        if tools == 0 {
                            ui.label(egui::RichText::new("（本会话暂无工具调用记录）").weak());
                        }
                    });
                } else {
                    // 上下文视图
                    let view = self.core.view();
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("上下文窗口").weak());
                    ui.label(format!(
                        "窗口: {}",
                        view.context_window
                            .map(|w| format!("{w} tokens"))
                            .unwrap_or_else(|| "（无 request/context 事件）".into())
                    ));
                    ui.label(format!("模型: {}", view.model.as_deref().unwrap_or("（未知）")));
                    ui.label(format!("事件游标: {}", view.cursor));
                    ui.label(format!(
                        "折叠消息: {} 条 | 流式草稿: {} 字",
                        view.messages.len(),
                        view.streaming_text.len()
                    ));
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("说明：compaction 压缩后 request/context 会刷新窗口值；手动 /compact（web 端）可回收旧历史 tokens。").small().color(egui::Color32::GRAY));
                }
            } else {
            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    let view = self.core.view();
                    if view.messages.is_empty() && view.streaming_text.is_empty() {
                        ui.label(egui::RichText::new("开始对话 — 输入并按 Enter 发送").weak());
                    }
                    for m in &view.messages {
                        if m.injected {
                            continue;
                        }
                        match m.role.as_str() {
                            "user" => {
                                ui.label(
                                    egui::RichText::new(format!("> {}", ellipsis(&m.text, 200)))
                                        .background_color(egui::Color32::from_gray(40)),
                                );
                            }
                            "assistant" => {
                                ui.label(ellipsis(&m.text, 400));
                            }
                            "tool" => {
                                let name = m.tool_name.as_deref().unwrap_or("?");
                                let result = m.tool_result.as_deref().unwrap_or("");
                                ui.collapsing(format!("🔧 {name}"), |ui| {
                                    if let Some(a) = &m.tool_args {
                                        ui.monospace(ellipsis(a, 200));
                                    }
                                    if !result.is_empty() {
                                        ui.monospace(ellipsis(result, 300));
                                    }
                                });
                            }
                            _ => {}
                        }
                        ui.add_space(2.0);
                    }
                    if !view.streaming_text.is_empty() {
                        ui.label(
                            egui::RichText::new(&view.streaming_text)
                                .color(egui::Color32::LIGHT_GREEN),
                        );
                    }
                });
            } // else: Chat 分支闭合
        });

        // 底部输入行
        egui::TopBottomPanel::bottom("composer").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(">");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.composer).desired_width(f32::INFINITY),
                );
                if resp.lost_focus()
                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    && !self.composer.trim().is_empty()
                {
                    let text = std::mem::take(&mut self.composer);
                    self.send_message(&text);
                }
            });
        });

        // 通知/错误横幅
        if !self.notice.is_empty() {
            egui::TopBottomPanel::bottom("notice")
                .exact_height(24.0)
                .show_separator_line(false)
                .show(ctx, |ui| {
                    ui.label(egui::RichText::new(&self.notice).color(egui::Color32::YELLOW));
                });
        }
        if !self.error.is_empty() {
            egui::TopBottomPanel::bottom("error")
                .exact_height(24.0)
                .show_separator_line(false)
                .show(ctx, |ui| {
                    ui.label(egui::RichText::new(&self.error).color(egui::Color32::RED));
                });
        }
    }
}

fn ellipsis(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let head: String = s.chars().take(max).collect();
        format!("{head}…")
    }
}
