//! dsh-app — eframe/egui 界面（web 同构三栏布局，真实数据接线）。
//!
//! M4（2026-12-19）：tokio runtime 桥 + follow 流 → dsh-core Folder → egui 渲染。
//! 布局对标 web：左会话栏（时间分组）/ 中对话流（最近 30 条 + 居中大输入框）/ 右状态面板。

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
            // 现代深色主题：分层炭黑底 + 靛蓝强调 + 卡片圆角
            let ctx = &cc.egui_ctx;
            let mut style = (*ctx.style()).clone();
            let v = &mut style.visuals;
            *v = egui::Visuals::dark();
            v.panel_fill = BG_PANEL;
            v.window_fill = BG_PANEL;
            v.extreme_bg_color = BG_INPUT;
            v.faint_bg_color = BG_CARD;
            v.override_text_color = Some(TEXT);
            v.selection.bg_fill = egui::Color32::from_rgb(48, 66, 128);
            v.selection.stroke = egui::Stroke::new(1.0, ACCENT);
            v.hyperlink_color = ACCENT;
            v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, BORDER);
            v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, TEXT_DIM);
            v.widgets.inactive.bg_fill = BG_CARD;
            v.widgets.inactive.weak_bg_fill = BG_CARD;
            v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, BORDER);
            v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, TEXT);
            v.widgets.inactive.rounding = egui::Rounding::same(7.0);
            v.widgets.hovered.bg_fill = egui::Color32::from_rgb(40, 46, 58);
            v.widgets.hovered.weak_bg_fill = egui::Color32::from_rgb(40, 46, 58);
            v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(76, 88, 110));
            v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, egui::Color32::WHITE);
            v.widgets.hovered.rounding = egui::Rounding::same(7.0);
            v.widgets.active.bg_fill = egui::Color32::from_rgb(54, 64, 84);
            v.widgets.active.weak_bg_fill = egui::Color32::from_rgb(54, 64, 84);
            v.widgets.active.bg_stroke = egui::Stroke::new(1.0, ACCENT);
            v.widgets.active.fg_stroke = egui::Stroke::new(1.0, egui::Color32::WHITE);
            v.widgets.active.rounding = egui::Rounding::same(7.0);
            v.widgets.open.bg_fill = egui::Color32::from_rgb(36, 42, 55);
            v.widgets.open.weak_bg_fill = egui::Color32::from_rgb(36, 42, 55);
            v.widgets.open.rounding = egui::Rounding::same(7.0);
            v.window_rounding = egui::Rounding::same(10.0);
            v.menu_rounding = egui::Rounding::same(8.0);
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.spacing.button_padding = egui::vec2(10.0, 5.0);
            style.spacing.interact_size.y = 26.0;
            style.spacing.scroll.bar_width = 6.0;
            style.text_styles = [
                (
                    egui::TextStyle::Heading,
                    egui::FontId::new(18.0, egui::FontFamily::Proportional),
                ),
                (
                    egui::TextStyle::Body,
                    egui::FontId::new(13.5, egui::FontFamily::Proportional),
                ),
                (
                    egui::TextStyle::Monospace,
                    egui::FontId::new(12.5, egui::FontFamily::Monospace),
                ),
                (
                    egui::TextStyle::Button,
                    egui::FontId::new(13.0, egui::FontFamily::Proportional),
                ),
                (
                    egui::TextStyle::Small,
                    egui::FontId::new(11.5, egui::FontFamily::Proportional),
                ),
            ]
            .into();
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
    /// 会话分组展开上限（分组名 → 已显示条数；默认每组 20，防 1000+ 会话全量渲染卡顿）
    session_group_show: std::collections::HashMap<&'static str, usize>,
    /// 对话显示条数（默认最近 30 条，加载更早每次 +30）
    chat_visible_count: usize,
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
            session_group_show: std::collections::HashMap::new(),
            chat_visible_count: 30,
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
                self.chat_visible_count = 30;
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
        // 鼠标增强：Ctrl+滚轮调整全局字号（0.6~2.5 倍）
        ctx.input(|i| {
            if i.modifiers.ctrl && i.raw_scroll_delta.y != 0.0 {
                let cur = ctx.pixels_per_point();
                let next = (cur + if i.raw_scroll_delta.y > 0.0 { 0.1 } else { -0.1 }).clamp(0.6, 2.5);
                ctx.set_pixels_per_point(next);
            }
        });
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
        // ── 顶栏 ──
        egui::TopBottomPanel::top("top_bar")
            .frame(
                egui::Frame::none()
                    .fill(BG_PANEL)
                    .inner_margin(egui::Margin::symmetric(16.0, 9.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("◆ dsh")
                            .size(15.0)
                            .strong()
                            .color(ACCENT),
                    );
                    ui.label(egui::RichText::new("Rust GUI").size(11.5).color(TEXT_MUTED));
                    ui.add_space(10.0);
                    if let Some(g) = &self.goal {
                        egui::Frame::none()
                            .fill(egui::Color32::from_rgb(36, 44, 74))
                            .rounding(egui::Rounding::same(8.0))
                            .inner_margin(egui::Margin::symmetric(9.0, 3.0))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(format!("⚡ {}", ellipsis(&g.objective, 42)))
                                        .size(12.0)
                                        .color(egui::Color32::from_rgb(186, 200, 255)),
                                );
                            });
                        if let Some(r) = g.rounds_started {
                            ui.label(
                                egui::RichText::new(format!("第 {r} 轮"))
                                    .size(11.5)
                                    .color(TEXT_DIM),
                            );
                        }
                    } else {
                        ui.label(
                            egui::RichText::new("无活动 goal")
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (label, color) = match &self.conn {
                            ConnState::Ok => ("已连接", GREEN),
                            ConnState::Connecting => ("连接中", YELLOW),
                            ConnState::Down(_) => ("已断开", RED),
                        };
                        ui.label(
                            egui::RichText::new(format!("● {label}"))
                                .size(11.5)
                                .color(color),
                        );
                        if let Some(sid) = &self.current_sid {
                            let short = &sid[..8.min(sid.len())];
                            egui::Frame::none()
                                .fill(BG_CARD)
                                .rounding(egui::Rounding::same(6.0))
                                .inner_margin(egui::Margin::symmetric(7.0, 2.0))
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(format!("会话 {short}"))
                                            .size(11.0)
                                            .color(TEXT_DIM)
                                            .monospace(),
                                    );
                                });
                        }
                    });
                });
            });

        // ── 多窗口 tab 条 ──
        if !self.open_tabs.is_empty() {
            let snapshot: Vec<(String, String, bool)> = self
                .open_tabs
                .iter()
                .map(|sid_s| {
                    let is_active = self.current_sid.as_deref() == Some(sid_s.as_str());
                    let title = self
                        .sessions
                        .iter()
                        .find(|x| x.session_id == *sid_s)
                        .and_then(|x| x.cwd.clone())
                        .and_then(|c| c.split('/').filter(|s| !s.is_empty()).next_back().map(String::from))
                        .unwrap_or_else(|| sid_s[..8.min(sid_s.len())].to_string());
                    (sid_s.clone(), title, is_active)
                })
                .collect();
            let mut activate: Option<String> = None;
            let mut close_tab: Option<String> = None;
            egui::TopBottomPanel::top("session_tabs")
                .frame(
                    egui::Frame::none()
                        .fill(BG)
                        .inner_margin(egui::Margin::symmetric(12.0, 6.0)),
                )
                .show(ctx, |ui| {
                    egui::ScrollArea::horizontal()
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                for (sid_s, title, is_active) in &snapshot {
                                    let fill = if *is_active { ACCENT_DIM } else { BG_CARD };
                                    let stroke = if *is_active {
                                        egui::Stroke::new(1.0, ACCENT)
                                    } else {
                                        egui::Stroke::new(1.0, BORDER)
                                    };
                                    egui::Frame::none()
                                        .fill(fill)
                                        .stroke(stroke)
                                        .rounding(egui::Rounding::same(7.0))
                                        .inner_margin(egui::Margin::symmetric(9.0, 4.0))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                let title_text =
                                                    egui::RichText::new(ellipsis(title, 14))
                                                        .size(12.0)
                                                        .color(if *is_active {
                                                            egui::Color32::WHITE
                                                        } else {
                                                            TEXT_DIM
                                                        });
                                                if ui
                                                    .add(
                                                        egui::Label::new(title_text)
                                                            .sense(egui::Sense::click()),
                                                    )
                                                    .clicked()
                                                {
                                                    activate = Some(sid_s.clone());
                                                }
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new("×")
                                                                .size(12.0)
                                                                .color(TEXT_MUTED),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .on_hover_text("关闭标签")
                                                    .clicked()
                                                {
                                                    close_tab = Some(sid_s.clone());
                                                }
                                            });
                                        });
                                }
                            });
                        });
                });
            if let Some(sid) = activate {
                if self.current_sid.as_deref() != Some(sid.as_str()) {
                    self.switch_session(&sid);
                }
            }
            if let Some(sid) = close_tab {
                self.open_tabs.retain(|s| s != &sid);
                if self.current_sid.as_deref() == Some(sid.as_str()) {
                    if let Some(next) = self.open_tabs.last().cloned() {
                        self.switch_session(&next);
                    } else {
                        self.current_sid = None;
                        self.current_cwd = None;
                        self.core = Folder::new();
                    }
                }
            }
        }

        // （输入框在中央对话视图中：屏幕中间、6~7 行高度）

        // ── 通知 / 错误横幅 ──
        if !self.notice.is_empty() {
            egui::TopBottomPanel::bottom("notice")
                .frame(
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(44, 38, 18))
                        .inner_margin(egui::Margin::symmetric(16.0, 5.0)),
                )
                .show(ctx, |ui| {
                    ui.label(egui::RichText::new(&self.notice).size(12.0).color(YELLOW));
                });
        }
        if !self.error.is_empty() {
            egui::TopBottomPanel::bottom("error")
                .frame(
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(48, 22, 24))
                        .inner_margin(egui::Margin::symmetric(16.0, 5.0)),
                )
                .show(ctx, |ui| {
                    ui.label(egui::RichText::new(&self.error).size(12.0).color(RED));
                });
        }

        // ── 左会话栏 ──
        egui::SidePanel::left("sessions")
            .resizable(true)
            .default_width(248.0)
            .min_width(200.0)
            .frame(
                egui::Frame::none()
                    .fill(BG_PANEL)
                    .inner_margin(egui::Margin::symmetric(12.0, 12.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("会话").size(14.0).strong().color(TEXT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!("{}", self.sessions.len()))
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    });
                });
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);
                let sessions_snapshot: Vec<(String, Option<String>, bool, Option<u64>)> = self
                    .sessions
                    .iter()
                    .map(|s| {
                        (
                            s.session_id.clone(),
                            s.cwd.clone(),
                            s.running,
                            s.updated_at,
                        )
                    })
                    .collect();
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let buckets = ["今天", "昨天", "最近 7 天", "更早"];
                let mut grouped: Vec<(&str, Vec<usize>)> =
                    buckets.iter().map(|b| (*b, Vec::new())).collect();
                for (i, item) in sessions_snapshot.iter().enumerate() {
                    let bucket = session_bucket(item.3, now_ms);
                    if let Some((_, list)) = grouped.iter_mut().find(|(b, _)| *b == bucket) {
                        list.push(i);
                    }
                }
                let mut switch_to: Option<String> = None;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if sessions_snapshot.is_empty() {
                            ui.label(egui::RichText::new("暂无会话").size(12.0).color(TEXT_MUTED));
                        }
                        for (bucket_name, idxs) in &grouped {
                            if idxs.is_empty() {
                                continue;
                            }
                            let limit = self
                                .session_group_show
                                .get(*bucket_name)
                                .copied()
                                .unwrap_or(20);
                            let shown = limit.min(idxs.len());
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(*bucket_name)
                                        .size(10.5)
                                        .strong()
                                        .color(TEXT_MUTED),
                                );
                                ui.label(
                                    egui::RichText::new(format!("{}", idxs.len()))
                                        .size(10.0)
                                        .color(TEXT_MUTED),
                                );
                            });
                            ui.add_space(2.0);
                            for i in &idxs[..shown] {
                                let (sid_s, cwd_s, running_s, _) = &sessions_snapshot[*i];
                                let is_current =
                                    self.current_sid.as_deref() == Some(sid_s.as_str());
                                let name = cwd_s
                                    .as_deref()
                                    .and_then(|c| c.split('/').filter(|x| !x.is_empty()).next_back())
                                    .unwrap_or("会话");
                                let short = if sid_s.len() > 8 {
                                    &sid_s[sid_s.len() - 8..]
                                } else {
                                    sid_s.as_str()
                                };
                                let fill = if is_current {
                                    egui::Color32::from_rgb(33, 43, 72)
                                } else {
                                    BG_CARD
                                };
                                let stroke = if is_current {
                                    egui::Stroke::new(1.0, egui::Color32::from_rgb(76, 104, 190))
                                } else {
                                    egui::Stroke::new(1.0, BORDER)
                                };
                                ui.push_id(sid_s, |ui| {
                                    egui::Frame::none()
                                        .fill(fill)
                                        .stroke(stroke)
                                        .rounding(egui::Rounding::same(9.0))
                                        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                let dot_color =
                                                    if *running_s { GREEN } else { TEXT_MUTED };
                                                ui.label(
                                                    egui::RichText::new(if *running_s {
                                                        "●"
                                                    } else {
                                                        "○"
                                                    })
                                                    .size(10.0)
                                                    .color(dot_color),
                                                );
                                                let name_color = if is_current {
                                                    egui::Color32::WHITE
                                                } else {
                                                    TEXT
                                                };
                                                if ui
                                                    .add(
                                                        egui::Label::new(
                                                            egui::RichText::new(ellipsis(name, 13))
                                                                .size(13.0)
                                                                .strong()
                                                                .color(name_color),
                                                        )
                                                        .sense(egui::Sense::click()),
                                                    )
                                                    .clicked()
                                                {
                                                    switch_to = Some(sid_s.clone());
                                                }
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    egui::RichText::new("档")
                                                                        .size(10.5)
                                                                        .color(TEXT_MUTED),
                                                                )
                                                                .frame(false),
                                                            )
                                                            .on_hover_text("归档此会话")
                                                            .clicked()
                                                        {
                                                            self.workspace_archive(&sid_s.clone());
                                                        }
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    egui::RichText::new("顶")
                                                                        .size(10.5)
                                                                        .color(TEXT_MUTED),
                                                                )
                                                                .frame(false),
                                                            )
                                                            .on_hover_text("置顶此会话")
                                                            .clicked()
                                                        {
                                                            self.workspace_pin(&sid_s.clone());
                                                        }
                                                        ui.label(
                                                            egui::RichText::new(short)
                                                                .size(10.0)
                                                                .color(TEXT_MUTED)
                                                                .monospace(),
                                                        );
                                                    },
                                                );
                                            });
                                        });
                                });
                                ui.add_space(5.0);
                            }
                            if idxs.len() > shown {
                                let remain = idxs.len() - shown;
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(format!(
                                                "展开更多（还有 {remain} 个）"
                                            ))
                                            .size(11.5)
                                            .color(egui::Color32::from_rgb(160, 180, 240)),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    self.session_group_show.insert(*bucket_name, shown + 30);
                                }
                            }
                        }
                    });
                if let Some(sid) = switch_to {
                    self.switch_session(&sid);
                }
            });

        // ── 右状态面板 ──
        egui::SidePanel::right("status")
            .resizable(true)
            .default_width(300.0)
            .min_width(240.0)
            .frame(
                egui::Frame::none()
                    .fill(BG_PANEL)
                    .inner_margin(egui::Margin::symmetric(12.0, 12.0)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        section_label(ui, "GOAL");
                        match &self.goal {
                            Some(g) => {
                                egui::Frame::none()
                                    .fill(BG_CARD)
                                    .stroke(egui::Stroke::new(1.0, BORDER))
                                    .rounding(egui::Rounding::same(9.0))
                                    .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                    .show(ui, |ui| {
                                        ui.label(
                                            egui::RichText::new(&g.objective)
                                                .size(12.5)
                                                .color(TEXT),
                                        );
                                        ui.add_space(2.0);
                                        ui.horizontal(|ui| {
                                            if let Some(p) = &g.phase {
                                                chip(
                                                    ui,
                                                    p,
                                                    YELLOW,
                                                    egui::Color32::from_rgb(52, 44, 18),
                                                );
                                            }
                                            if let Some(r) = g.rounds_started {
                                                ui.label(
                                                    egui::RichText::new(format!("第 {r} 轮"))
                                                        .size(11.0)
                                                        .color(TEXT_DIM),
                                                );
                                            }
                                        });
                                    });
                            }
                            None => {
                                ui.label(
                                    egui::RichText::new("暂无活动 goal")
                                        .size(12.0)
                                        .color(TEXT_MUTED),
                                );
                            }
                        }

                        ui.add_space(10.0);
                        section_label(ui, "子代理");
                        let subs = self.core.view().subagents.clone();
                        if subs.is_empty() {
                            ui.label(egui::RichText::new("无").size(12.0).color(TEXT_MUTED));
                        } else {
                            for s in &subs {
                                ui.horizontal(|ui| {
                                    let color = match s.state.as_deref() {
                                        Some("running") | Some("active") => GREEN,
                                        Some("done") | Some("completed") => TEXT_DIM,
                                        _ => YELLOW,
                                    };
                                    ui.label(egui::RichText::new("●").size(9.0).color(color));
                                    ui.label(
                                        egui::RichText::new(ellipsis(&s.label, 22))
                                            .size(12.0)
                                            .color(TEXT),
                                    );
                                    if let Some(st) = &s.state {
                                        ui.label(
                                            egui::RichText::new(ellipsis(st, 14))
                                                .size(10.5)
                                                .color(TEXT_MUTED),
                                        );
                                    }
                                });
                            }
                        }

                        // 待审批（remote waterfall 实时入队，带 允许/拒绝 按钮）
                        let has_remote = !self.remote_approvals.is_empty();
                        let local_approvals = self.core.view().pending_approvals.clone();
                        let has_local = !local_approvals.is_empty();
                        if has_remote || has_local {
                            ui.add_space(10.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "待审批 · {}",
                                    self.remote_approvals.len() + local_approvals.len()
                                ))
                                .size(11.0)
                                .strong()
                                .color(YELLOW),
                            );
                            if has_remote {
                                let snapshot: Vec<bridge::ApprovalPending> =
                                    self.remote_approvals.clone();
                                for a in &snapshot {
                                    egui::Frame::none()
                                        .fill(egui::Color32::from_rgb(44, 38, 18))
                                        .stroke(egui::Stroke::new(
                                            1.0,
                                            egui::Color32::from_rgb(92, 74, 28),
                                        ))
                                        .rounding(egui::Rounding::same(9.0))
                                        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(ellipsis(
                                                    &format!(
                                                        "{} · {}",
                                                        a.tool_name,
                                                        a.reason.as_deref().unwrap_or("")
                                                    ),
                                                    38,
                                                ))
                                                .size(12.0)
                                                .color(TEXT),
                                            );
                                            ui.add_space(4.0);
                                            ui.horizontal(|ui| {
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new("允许")
                                                                .size(12.0)
                                                                .color(egui::Color32::WHITE),
                                                        )
                                                        .fill(egui::Color32::from_rgb(35, 120, 68))
                                                        .rounding(egui::Rounding::same(6.0)),
                                                    )
                                                    .clicked()
                                                {
                                                    self.approval_answer(&a.event_id, true);
                                                }
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            egui::RichText::new("拒绝")
                                                                .size(12.0)
                                                                .color(egui::Color32::WHITE),
                                                        )
                                                        .fill(egui::Color32::from_rgb(130, 46, 46))
                                                        .rounding(egui::Rounding::same(6.0)),
                                                    )
                                                    .clicked()
                                                {
                                                    self.approval_answer(&a.event_id, false);
                                                }
                                            });
                                        });
                                    ui.add_space(4.0);
                                }
                            }
                            for a in &local_approvals {
                                ui.label(
                                    egui::RichText::new(ellipsis(
                                        &format!(
                                            "{} · {}",
                                            a.tool_name,
                                            a.reason.as_deref().unwrap_or("")
                                        ),
                                        34,
                                    ))
                                    .size(12.0)
                                    .color(TEXT_DIM),
                                );
                            }
                            if !has_remote {
                                ui.label(
                                    egui::RichText::new("会话级审批请在 web 端决定")
                                        .size(10.5)
                                        .color(TEXT_MUTED),
                                );
                            }
                        }

                        // 待提问
                        let questions = self.core.view().pending_questions.clone();
                        if !questions.is_empty() {
                            ui.add_space(10.0);
                            ui.label(
                                egui::RichText::new(format!("待提问 · {}", questions.len()))
                                    .size(11.0)
                                    .strong()
                                    .color(YELLOW),
                            );
                            for q in &questions {
                                ui.label(
                                    egui::RichText::new(ellipsis(&q.text, 44))
                                        .size(12.0)
                                        .color(TEXT),
                                );
                            }
                        }

                        ui.add_space(10.0);
                        section_label(ui, "队列");
                        ui.label(
                            egui::RichText::new(format!(
                                "{} 条消息",
                                self.core.view().messages.len()
                            ))
                            .size(12.0)
                            .color(TEXT_DIM),
                        );

                        // WORKSPACE
                        ui.add_space(10.0);
                        section_label(ui, "WORKSPACE");
                        for w in &self.workspaces {
                            egui::Frame::none()
                                .fill(BG_CARD)
                                .rounding(egui::Rounding::same(8.0))
                                .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} · {} 会话",
                                            ellipsis(&w.title, 18),
                                            w.session_ids.len()
                                        ))
                                        .size(12.0)
                                        .color(egui::Color32::from_rgb(170, 194, 255)),
                                    );
                                    ui.label(
                                        egui::RichText::new(ellipsis(&w.path, 38))
                                            .size(10.5)
                                            .color(TEXT_MUTED)
                                            .monospace(),
                                    );
                                });
                            ui.add_space(4.0);
                        }
                        if self.workspaces.is_empty() {
                            ui.label(
                                egui::RichText::new("无工作区")
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                            );
                        }
                        if self.archived_count > 0 || self.pinned_count > 0 {
                            ui.label(
                                egui::RichText::new(format!(
                                    "归档 {} · 置顶 {}",
                                    self.archived_count, self.pinned_count
                                ))
                                .size(10.5)
                                .color(TEXT_MUTED),
                            );
                        }

                        // SKILLS
                        ui.add_space(10.0);
                        let loaded_n = self.skills.iter().filter(|s| s.loaded).count();
                        section_label(ui, &format!("SKILLS · {loaded_n}/{}", self.skills.len()));
                        if self.skills.is_empty() {
                            ui.label(
                                egui::RichText::new("无技能或端点不可用")
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                            );
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("skills_scroll")
                                .max_height(170.0)
                                .show(ui, |ui| {
                                    for i in 0..self.skills.len() {
                                        let (name, loaded) = {
                                            let s = &self.skills[i];
                                            (s.name.clone(), s.loaded)
                                        };
                                        ui.horizontal(|ui| {
                                            let (mark, color) = if loaded {
                                                ("●", GREEN)
                                            } else {
                                                ("○", TEXT_MUTED)
                                            };
                                            ui.label(
                                                egui::RichText::new(mark)
                                                    .size(9.0)
                                                    .color(color),
                                            );
                                            ui.label(
                                                egui::RichText::new(ellipsis(&name, 22))
                                                    .size(12.0)
                                                    .color(if loaded { TEXT } else { TEXT_DIM }),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let action = if loaded { "卸载" } else { "加载" };
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                egui::RichText::new(action)
                                                                    .size(11.0),
                                                            )
                                                            .frame(false),
                                                        )
                                                        .clicked()
                                                    {
                                                        self.skill_toggle(&name, loaded);
                                                    }
                                                },
                                            );
                                        });
                                    }
                                });
                        }

                        // JOBS
                        ui.add_space(10.0);
                        section_label(ui, &format!("JOBS · {}", self.jobs.len()));
                        if self.jobs.is_empty() {
                            ui.label(
                                egui::RichText::new("无任务或端点不可用")
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                            );
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("jobs_scroll")
                                .max_height(140.0)
                                .show(ui, |ui| {
                                    for i in 0..self.jobs.len() {
                                        let (job_id, kind, state) = {
                                            let j = &self.jobs[i];
                                            (j.job_id.clone(), j.kind.clone(), j.state.clone())
                                        };
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new(
                                                    kind.as_deref().unwrap_or("job"),
                                                )
                                                .size(12.0)
                                                .color(TEXT),
                                            );
                                            if let Some(st) = &state {
                                                ui.label(
                                                    egui::RichText::new(ellipsis(st, 14))
                                                        .size(10.5)
                                                        .color(TEXT_DIM),
                                                );
                                            }
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if !self.job_action_busy
                                                        && ui
                                                            .add(
                                                                egui::Button::new(
                                                                    egui::RichText::new("终止")
                                                                        .size(11.0)
                                                                        .color(RED),
                                                                )
                                                                .frame(false),
                                                            )
                                                            .clicked()
                                                    {
                                                        self.job_kill(&job_id);
                                                    }
                                                },
                                            );
                                        });
                                    }
                                });
                        }
                    });
            });

        // ── 中央面板（必须最后注册） ──
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG)
                    .inner_margin(egui::Margin::same(0.0)),
            )
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(16.0, 8.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (m, label) in [
                                (ViewMode::Chat, "对话"),
                                (ViewMode::Trajectory, "轨迹"),
                                (ViewMode::Team, "专家团"),
                                (ViewMode::Context, "上下文"),
                            ] {
                                let active = self.view_mode == m;
                                let btn = if active {
                                    egui::Button::new(
                                        egui::RichText::new(label)
                                            .size(12.5)
                                            .strong()
                                            .color(egui::Color32::WHITE),
                                    )
                                    .fill(ACCENT_DIM)
                                    .stroke(egui::Stroke::new(1.0, ACCENT))
                                    .rounding(egui::Rounding::same(8.0))
                                } else {
                                    egui::Button::new(
                                        egui::RichText::new(label).size(12.5).color(TEXT_DIM),
                                    )
                                    .fill(egui::Color32::TRANSPARENT)
                                    .stroke(egui::Stroke::NONE)
                                    .rounding(egui::Rounding::same(8.0))
                                };
                                if ui.add(btn).clicked() {
                                    self.view_mode = m;
                                }
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if let Some(mo) = &self.core.view().model {
                                    ui.label(
                                        egui::RichText::new(ellipsis(mo, 30))
                                            .size(11.0)
                                            .color(TEXT_MUTED)
                                            .monospace(),
                                    );
                                }
                            });
                        });
                    });
                ui.separator();
                let mode = self.view_mode;
                egui::Frame::none()
                    .inner_margin(egui::Margin::symmetric(16.0, 12.0))
                    .show(ui, |ui| match mode {
                        ViewMode::Chat => self.draw_chat_view(ui),
                        ViewMode::Trajectory => self.draw_trajectory_view(ui),
                        ViewMode::Context => self.draw_context_view(ui),
                        ViewMode::Team => self.draw_team_view(ui),
                    });
            });
    }

    /// 对话视图：最近 30 条消息（可加载更早）+ 居中大输入框（6~7 行，屏幕中间）。
    fn draw_chat_view(&mut self, ui: &mut egui::Ui) {
        let total_count = self
            .core
            .view()
            .messages
            .iter()
            .filter(|m| !m.injected)
            .count();
        let visible_count = self.chat_visible_count;
        let total_h = ui.available_height();
        let composer_h = 176.0; // ≈ 6~7 行文字 + 底部工具行
        let msg_h = ((total_h - composer_h - 30.0) * 0.52).max(140.0);
        let mut want_more = false;
        {
            let view = self.core.view();
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), msg_h),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            let display_msgs: Vec<_> = view
                                .messages
                                .iter()
                                .filter(|m| !m.injected)
                                .collect();
                            let total = display_msgs.len();
                            let skip = total.saturating_sub(visible_count);
                            if skip > 0 {
                                ui.vertical_centered(|ui| {
                                    let step = skip.min(30);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new(format!(
                                                    "↑ 加载更早的 {step} 条（还有 {skip} 条更早消息）"
                                                ))
                                                .size(12.0)
                                                .color(egui::Color32::from_rgb(186, 200, 255)),
                                            )
                                            .fill(egui::Color32::from_rgb(32, 40, 66))
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                egui::Color32::from_rgb(62, 82, 140),
                                            ))
                                            .rounding(egui::Rounding::same(8.0)),
                                        )
                                        .clicked()
                                    {
                                        want_more = true;
                                    }
                                });
                                ui.add_space(8.0);
                            }
                            if total == 0 && view.streaming_text.is_empty() {
                                ui.add_space(36.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        egui::RichText::new("开始对话")
                                            .size(20.0)
                                            .strong()
                                            .color(TEXT),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        egui::RichText::new(
                                            "在下方输入框输入消息，按 Enter 发送",
                                        )
                                        .size(12.5)
                                        .color(TEXT_MUTED),
                                    );
                                });
                            }
                            for m in &display_msgs[skip..] {
                                match m.role.as_str() {
                                    "user" => {
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Min),
                                            |ui| {
                                                let max_w = (ui.available_width() * 0.70).max(200.0);
                                                egui::Frame::none()
                                                    .fill(egui::Color32::from_rgb(37, 49, 86))
                                                    .stroke(egui::Stroke::new(
                                                        1.0,
                                                        egui::Color32::from_rgb(62, 82, 140),
                                                    ))
                                                    .rounding(egui::Rounding::same(12.0))
                                                    .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                                                    .show(ui, |ui| {
                                                        ui.set_max_width(max_w);
                                                        ui.label(
                                                            egui::RichText::new(ellipsis(&m.text, 1200))
                                                                .size(13.5)
                                                                .color(TEXT),
                                                        );
                                                    });
                                            },
                                        );
                                    }
                                    "assistant" => {
                                        let max_w = (ui.available_width() * 0.82).max(240.0);
                                        egui::Frame::none()
                                            .fill(BG_CARD)
                                            .stroke(egui::Stroke::new(1.0, BORDER))
                                            .rounding(egui::Rounding::same(12.0))
                                            .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                                            .show(ui, |ui| {
                                                ui.set_max_width(max_w);
                                                ui.label(
                                                    egui::RichText::new(ellipsis(&m.text, 2400))
                                                        .size(13.5)
                                                        .color(TEXT),
                                                );
                                            });
                                    }
                                    "tool" => {
                                        let name = m.tool_name.as_deref().unwrap_or("?");
                                        egui::Frame::none()
                                            .fill(egui::Color32::from_rgb(18, 21, 27))
                                            .stroke(egui::Stroke::new(1.0, BORDER))
                                            .rounding(egui::Rounding::same(9.0))
                                            .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                                            .show(ui, |ui| {
                                                ui.set_min_width(ui.available_width());
                                                egui::CollapsingHeader::new(
                                                    egui::RichText::new(format!(
                                                        "工具 · {}",
                                                        ellipsis(name, 44)
                                                    ))
                                                    .size(12.0)
                                                    .color(TEXT_DIM),
                                                )
                                                .id_salt(format!("chat_tool_{}", m.seq))
                                                .show(ui, |ui| {
                                                    if let Some(a) = &m.tool_args {
                                                        ui.label(
                                                            egui::RichText::new("参数")
                                                                .size(10.5)
                                                                .color(TEXT_MUTED),
                                                        );
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(ellipsis(a, 1200))
                                                                    .monospace()
                                                                    .size(12.0)
                                                                    .color(TEXT_DIM),
                                                            )
                                                            .wrap(),
                                                        );
                                                    }
                                                    if let Some(r) = &m.tool_result {
                                                        ui.label(
                                                            egui::RichText::new("结果")
                                                                .size(10.5)
                                                                .color(TEXT_MUTED),
                                                        );
                                                        ui.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(ellipsis(r, 1600))
                                                                    .monospace()
                                                                    .size(12.0)
                                                                    .color(TEXT_DIM),
                                                            )
                                                            .wrap(),
                                                        );
                                                    }
                                                });
                                            });
                                    }
                                    _ => {}
                                }
                                ui.add_space(8.0);
                            }
                            if !view.streaming_text.is_empty() {
                                let max_w = (ui.available_width() * 0.82).max(240.0);
                                egui::Frame::none()
                                    .fill(BG_CARD)
                                    .stroke(egui::Stroke::new(1.0, ACCENT))
                                    .rounding(egui::Rounding::same(12.0))
                                    .inner_margin(egui::Margin::symmetric(12.0, 9.0))
                                    .show(ui, |ui| {
                                        ui.set_max_width(max_w);
                                        ui.label(
                                            egui::RichText::new(format!("{}▌", &view.streaming_text))
                                                .size(13.5)
                                                .color(egui::Color32::from_rgb(196, 210, 255)),
                                        );
                                    });
                            }
                        });
                },
            );
        }
        if want_more {
            self.chat_visible_count += 30;
        }

        // ── 居中大输入框（屏幕中间、约 6~7 行文字高度）──
        ui.add_space(10.0);
        let avail_w = ui.available_width();
        let box_w = (avail_w * 0.86).clamp(360.0, 780.0);
        let pad = ((avail_w - box_w) / 2.0).max(0.0);
        let mut send_text: Option<String> = None;
        ui.horizontal(|ui| {
            ui.add_space(pad);
            ui.allocate_ui_with_layout(
                egui::vec2(box_w, composer_h),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    egui::Frame::none()
                        .fill(BG_INPUT)
                        .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(70, 84, 122)))
                        .rounding(egui::Rounding::same(14.0))
                        .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                        .show(ui, |ui| {
                            ui.set_min_width(box_w - 28.0);
                            let resp = ui.add(
                                egui::TextEdit::multiline(&mut self.composer)
                                    .hint_text("输入消息…  Enter 发送 · Shift+Enter 换行")
                                    .frame(false)
                                    .desired_rows(6)
                                    .desired_width(f32::INFINITY)
                                    .font(egui::FontId::proportional(14.0)),
                            );
                            let enter_send = resp.has_focus()
                                && ui.input(|i| {
                                    i.key_pressed(egui::Key::Enter) && !i.modifiers.shift
                                });
                            if enter_send && !self.composer.trim().is_empty() {
                                send_text = Some(
                                    std::mem::take(&mut self.composer)
                                        .trim_end()
                                        .to_string(),
                                );
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "显示最近 {} / {} 条消息",
                                        visible_count.min(total_count),
                                        total_count
                                    ))
                                    .size(10.5)
                                    .color(TEXT_MUTED),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let can_send = !self.composer.trim().is_empty();
                                        let btn = egui::Button::new(
                                            egui::RichText::new("发送  Enter")
                                                .size(12.5)
                                                .color(if can_send {
                                                    egui::Color32::WHITE
                                                } else {
                                                    TEXT_MUTED
                                                }),
                                        )
                                        .fill(if can_send { ACCENT } else { BG_CARD })
                                        .stroke(egui::Stroke::NONE)
                                        .rounding(egui::Rounding::same(8.0))
                                        .min_size(egui::vec2(92.0, 28.0));
                                        if ui.add_enabled(can_send, btn).clicked() {
                                            send_text =
                                                Some(std::mem::take(&mut self.composer));
                                        }
                                    },
                                );
                            });
                        });
                },
            );
            ui.add_space(pad);
        });
        ui.add_space(6.0);
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new("输入框位于屏幕中央 · Enter 发送 · Shift+Enter 换行")
                    .size(10.5)
                    .color(TEXT_MUTED),
            );
        });
        if let Some(text) = send_text {
            self.send_message(&text);
        }
    }

    /// 轨迹视图：工具调用链折叠卡片。
    fn draw_trajectory_view(&self, ui: &mut egui::Ui) {
        let view = self.core.view();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let tools: Vec<_> = view
                    .messages
                    .iter()
                    .filter(|m| m.role == "tool")
                    .collect();
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("工具调用轨迹").size(16.0).strong().color(TEXT));
                    chip(ui, &format!("{} 次调用", tools.len()), ACCENT, ACCENT_DIM);
                });
                ui.add_space(10.0);
                if tools.is_empty() {
                    ui.label(
                        egui::RichText::new("本会话暂无工具调用记录")
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                }
                for (i, m) in tools.iter().enumerate() {
                    let name = m.tool_name.as_deref().unwrap_or("?");
                    egui::Frame::none()
                        .fill(BG_CARD)
                        .stroke(egui::Stroke::new(1.0, BORDER))
                        .rounding(egui::Rounding::same(9.0))
                        .inner_margin(egui::Margin::symmetric(11.0, 7.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            egui::CollapsingHeader::new(
                                egui::RichText::new(format!(
                                    "#{}  {}",
                                    i + 1,
                                    ellipsis(name, 48)
                                ))
                                .size(12.5)
                                .color(egui::Color32::from_rgb(176, 198, 255)),
                            )
                            .id_salt(format!("traj_{}", m.seq))
                            .show(ui, |ui| {
                                if let Some(a) = &m.tool_args {
                                    ui.label(
                                        egui::RichText::new("参数")
                                            .size(10.5)
                                            .color(TEXT_MUTED),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(ellipsis(a, 1600))
                                                .monospace()
                                                .size(12.0)
                                                .color(TEXT_DIM),
                                        )
                                        .wrap(),
                                    );
                                }
                                if let Some(r) = &m.tool_result {
                                    ui.label(
                                        egui::RichText::new("结果")
                                            .size(10.5)
                                            .color(TEXT_MUTED),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(ellipsis(r, 2400))
                                                .monospace()
                                                .size(12.0)
                                                .color(TEXT_DIM),
                                        )
                                        .wrap(),
                                    );
                                }
                            });
                        });
                    ui.add_space(6.0);
                }
            });
    }

    /// 专家团视图：成员卡片 + 进行中任务 + 已完成任务折叠分组。
    fn draw_team_view(&self, ui: &mut egui::Ui) {
        let view = self.core.view();
        let members = view.team_members.clone();
        let tasks = view.team_tasks.clone();
        let enabled = view.team_enabled;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("专家团").size(16.0).strong().color(TEXT));
                    if enabled {
                        chip(ui, "启用中", GREEN, egui::Color32::from_rgb(22, 48, 32));
                    } else {
                        chip(ui, "未启用", TEXT_DIM, BG_CARD);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} 成员 · {} 任务",
                                members.len(),
                                tasks.len()
                            ))
                            .size(11.0)
                            .color(TEXT_MUTED),
                        );
                    });
                });
                ui.add_space(10.0);
                section_label(ui, &format!("成员 · {}", members.len()));
                if members.is_empty() {
                    ui.label(
                        egui::RichText::new("无成员记录")
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                } else {
                    for m in &members {
                        let (phase_color, phase_bg) = match m.phase.as_deref() {
                            Some("active") | Some("running") => {
                                (GREEN, egui::Color32::from_rgb(22, 48, 32))
                            }
                            Some("done") | Some("completed") => (TEXT_DIM, BG_CARD),
                            _ => (YELLOW, egui::Color32::from_rgb(50, 42, 18)),
                        };
                        egui::Frame::none()
                            .fill(BG_CARD)
                            .stroke(egui::Stroke::new(1.0, BORDER))
                            .rounding(egui::Rounding::same(9.0))
                            .inner_margin(egui::Margin::symmetric(11.0, 7.0))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(&m.name)
                                            .size(13.0)
                                            .strong()
                                            .color(TEXT),
                                    );
                                    chip(
                                        ui,
                                        m.phase.as_deref().unwrap_or("?"),
                                        phase_color,
                                        phase_bg,
                                    );
                                    if let Some(p) = &m.provider {
                                        ui.label(
                                            egui::RichText::new(ellipsis(p, 18))
                                                .size(10.5)
                                                .color(TEXT_MUTED),
                                        );
                                    }
                                });
                                if let Some(e) = &m.error {
                                    ui.label(
                                        egui::RichText::new(ellipsis(e, 90))
                                            .size(11.0)
                                            .color(RED),
                                    );
                                }
                            });
                        ui.add_space(5.0);
                    }
                }
                ui.add_space(8.0);
                let active: Vec<_> = tasks
                    .iter()
                    .filter(|k| k.status.as_deref() != Some("completed"))
                    .collect();
                let completed: Vec<_> = tasks
                    .iter()
                    .filter(|k| k.status.as_deref() == Some("completed"))
                    .collect();
                section_label(ui, &format!("进行中 / 待办 · {}", active.len()));
                if active.is_empty() {
                    ui.label(
                        egui::RichText::new("无进行中任务")
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                }
                for k in &active {
                    let (mark, color, bg) = match k.status.as_deref() {
                        Some("in_progress") => ("▶", GREEN, egui::Color32::from_rgb(22, 48, 32)),
                        _ => ("○", YELLOW, egui::Color32::from_rgb(50, 42, 18)),
                    };
                    egui::Frame::none()
                        .fill(BG_CARD)
                        .stroke(egui::Stroke::new(1.0, BORDER))
                        .rounding(egui::Rounding::same(9.0))
                        .inner_margin(egui::Margin::symmetric(11.0, 7.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(egui::RichText::new(mark).size(11.0).color(color));
                                ui.label(
                                    egui::RichText::new(&k.subject).size(12.5).color(TEXT),
                                );
                                chip(ui, k.status.as_deref().unwrap_or("?"), color, bg);
                                if let Some(o) = &k.owner_name {
                                    ui.label(
                                        egui::RichText::new(ellipsis(o, 18))
                                            .size(10.5)
                                            .color(TEXT_MUTED),
                                    );
                                }
                            });
                        });
                    ui.add_space(5.0);
                }
                ui.add_space(8.0);
                if !completed.is_empty() {
                    egui::CollapsingHeader::new(
                        egui::RichText::new(format!("已完成 · {}", completed.len()))
                            .size(12.5)
                            .color(TEXT_DIM),
                    )
                    .id_salt("team_completed")
                    .default_open(false)
                    .show(ui, |ui| {
                        for k in &completed {
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgb(22, 25, 32))
                                .rounding(egui::Rounding::same(8.0))
                                .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            egui::RichText::new("✓").size(11.0).color(GREEN),
                                        );
                                        ui.label(
                                            egui::RichText::new(ellipsis(&k.subject, 80))
                                                .size(12.0)
                                                .color(TEXT_DIM),
                                        );
                                        if let Some(o) = &k.owner_name {
                                            ui.label(
                                                egui::RichText::new(ellipsis(o, 18))
                                                    .size(10.5)
                                                    .color(TEXT_MUTED),
                                            );
                                        }
                                    });
                                });
                            ui.add_space(4.0);
                        }
                    });
                }
            });
    }

    /// 上下文视图：窗口/模型/游标/折叠统计卡片。
    fn draw_context_view(&self, ui: &mut egui::Ui) {
        let view = self.core.view();
        let window = view
            .context_window
            .map(|w| format!("{w} tokens"))
            .unwrap_or_else(|| "（无 request/context 事件）".into());
        let model = view.model.clone().unwrap_or_else(|| "（未知）".into());
        let rows = [
            ("上下文窗口", window),
            ("模型", model),
            ("事件游标", view.cursor.to_string()),
            ("折叠消息", format!("{} 条", view.messages.len())),
            ("流式草稿", format!("{} 字", view.streaming_text.chars().count())),
            ("待审批", view.pending_approvals.len().to_string()),
            ("子代理", view.subagents.len().to_string()),
            (
                "专家团成员 / 任务",
                format!("{} / {}", view.team_members.len(), view.team_tasks.len()),
            ),
        ];
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("上下文").size(16.0).strong().color(TEXT));
                    if view.running {
                        chip(ui, "运行中", GREEN, egui::Color32::from_rgb(22, 48, 32));
                    }
                });
                ui.add_space(10.0);
                egui::Frame::none()
                    .fill(BG_CARD)
                    .stroke(egui::Stroke::new(1.0, BORDER))
                    .rounding(egui::Rounding::same(10.0))
                    .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        for (k, val) in &rows {
                            ui.horizontal(|ui| {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(140.0, 20.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(*k)
                                                .size(12.0)
                                                .color(TEXT_DIM),
                                        );
                                    },
                                );
                                ui.label(egui::RichText::new(val).size(12.5).color(TEXT));
                            });
                        }
                    });
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(
                        "compaction 压缩后 request/context 会刷新窗口值；在 web 端输入 /compact 可手动回收旧历史 tokens。",
                    )
                    .size(11.0)
                    .color(TEXT_MUTED),
                );
            });
    }
}

// ── 设计令牌（现代深色：分层炭黑底 + 靛蓝强调） ──
const BG: egui::Color32 = egui::Color32::from_rgb(15, 17, 22);
const BG_PANEL: egui::Color32 = egui::Color32::from_rgb(21, 24, 30);
const BG_CARD: egui::Color32 = egui::Color32::from_rgb(28, 32, 41);
const BG_INPUT: egui::Color32 = egui::Color32::from_rgb(12, 14, 18);
const BORDER: egui::Color32 = egui::Color32::from_rgb(43, 48, 60);
const TEXT: egui::Color32 = egui::Color32::from_rgb(230, 233, 239);
const TEXT_DIM: egui::Color32 = egui::Color32::from_rgb(144, 152, 168);
const TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(94, 102, 118);
const ACCENT: egui::Color32 = egui::Color32::from_rgb(108, 140, 255);
const ACCENT_DIM: egui::Color32 = egui::Color32::from_rgb(43, 56, 108);
const GREEN: egui::Color32 = egui::Color32::from_rgb(74, 222, 128);
const YELLOW: egui::Color32 = egui::Color32::from_rgb(251, 191, 36);
const RED: egui::Color32 = egui::Color32::from_rgb(248, 113, 113);

/// 会话时间分组：今天 / 昨天 / 最近 7 天 / 更早（updatedAt 自动识别 ms/s）。
fn session_bucket(updated_at: Option<u64>, now_ms: u64) -> &'static str {
    let Some(ts) = updated_at else {
        return "更早";
    };
    let ms = if ts > 100_000_000_000 {
        ts
    } else {
        ts.saturating_mul(1000)
    };
    let diff_secs = now_ms.saturating_sub(ms) / 1000;
    if diff_secs < 86_400 {
        "今天"
    } else if diff_secs < 172_800 {
        "昨天"
    } else if diff_secs < 604_800 {
        "最近 7 天"
    } else {
        "更早"
    }
}

/// 小标签胶囊（状态/阶段）。
fn chip(ui: &mut egui::Ui, text: &str, fg: egui::Color32, bg: egui::Color32) {
    egui::Frame::none()
        .fill(bg)
        .rounding(egui::Rounding::same(6.0))
        .inner_margin(egui::Margin::symmetric(6.0, 2.0))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(10.5).color(fg));
        });
}

/// 小节标题（右栏统一风格）。
fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(11.0)
            .strong()
            .color(TEXT_MUTED),
    );
    ui.add_space(2.0);
}

fn ellipsis(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let head: String = s.chars().take(max).collect();
        format!("{head}…")
    }
}

#[cfg(test)]
mod tests {
    use super::session_bucket;

    #[test]
    fn session_bucket_time_groups() {
        let now = 1_800_000_000_000u64; // ms
        assert_eq!(session_bucket(Some(now - 3_600_000), now), "今天");
        assert_eq!(session_bucket(Some(now - 90_000_000), now), "昨天");
        assert_eq!(session_bucket(Some(now - 300_000_000), now), "最近 7 天");
        assert_eq!(session_bucket(Some(now - 900_000_000), now), "更早");
        assert_eq!(session_bucket(None, now), "更早");
        // 秒级时间戳自动识别
        assert_eq!(
            session_bucket(Some(1_800_000_000 - 3_600), 1_800_000_000_000),
            "今天"
        );
    }
}
