//! dsh-app bridge — tokio runtime 线程与 egui 主线程的事件桥。
//!
//! egui 主线程每帧 `poll()` 非阻塞收取 AppEvent；网络动作经 `spawn()` 投到
//! tokio runtime 执行。channel 容量有限（背压丢弃旧通知类事件，保留数据类）。

use std::sync::mpsc::{Receiver, SyncSender};
use std::thread::JoinHandle;

/// UI 消费的应用事件。
#[derive(Debug, Clone)]
pub enum AppEvent {
    /// 会话清单更新（running 置顶）
    Sessions(Vec<SessionSummary>),
    /// 当前会话 goal 更新
    Goal(Option<GoalSummary>),
    /// follow 流 value 帧（snapshot/assistant-stream/event，交 core Folder 处理）
    FollowFrame(serde_json::Value),
    /// 提示消息（notice）
    Notice(String),
    /// 错误横幅
    Error(String),
    /// 已选定当前会话（sid, cwd, agentPreset）
    SessionPicked(String, Option<String>, Option<String>),
    /// goal 操作完成通知
    GoalActionDone(String),
    /// 技能清单更新
    Skills(Vec<SkillSummary>),
    /// 任务清单更新
    Jobs(Vec<JobSummary>),
    /// 任务操作（kill 等）完成通知
    JobActionDone(String),
    /// host 连接失败（bootstrap/请求不可达）——UI 显示状态页而非空白
    ConnDown(String),
    /// host 连接恢复
    ConnOk,
    /// workspace 树基线（mux workspace/follow 首帧）
    Workspaces(Vec<WorkspaceSummary>, Vec<String>, Vec<String>),
    /// 远端审批请求（$events waterfall：approval/request）
    ApprovalRequested(ApprovalPending),
    /// 远端审批应答完成
    ApprovalAnswered(String),
    /// $events 流就绪（clientId 已取得）
    EventsReady(String),
}

/// 远端待审批项（waterfall approval/request）。
#[derive(Debug, Clone)]
pub struct ApprovalPending {
    pub event_id: String,
    pub tool_name: String,
    pub reason: Option<String>,
}

/// 工作区摘要（workspace/follow baseline 条目）。
#[derive(Debug, Clone)]
pub struct WorkspaceSummary {
    pub workspace_id: String,
    pub path: String,
    pub title: String,
    pub session_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SessionSummary {
    pub session_id: String,
    pub cwd: Option<String>,
    pub running: bool,
    pub blank: bool,
    pub agent_preset: Option<String>,
    pub updated_at: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct GoalSummary {
    pub objective: String,
    pub phase: Option<String>,
    pub rounds_started: Option<i64>,
    /// goal id（goals/pause|resume|clear 的 ref 参数）
    pub goal_id: Option<String>,
    /// 当前 revision（GoalRef 的乐观并发控制）
    pub revision: Option<u64>,
}

/// 技能摘要（skills/list 条目）。
#[derive(Debug, Clone)]
pub struct SkillSummary {
    pub name: String,
    pub loaded: bool,
    pub description: Option<String>,
}

/// 任务摘要（job/list 条目）。
#[derive(Debug, Clone)]
pub struct JobSummary {
    pub job_id: String,
    pub kind: Option<String>,
    pub state: Option<String>,
}

/// tokio runtime 桥：持有 runtime 线程与事件通道。
pub struct RuntimeBridge {
    runtime: std::sync::Arc<tokio::runtime::Runtime>,
    events: Receiver<AppEvent>,
    tx: SyncSender<AppEvent>,
    _handle: JoinHandle<()>,
}

impl RuntimeBridge {
    /// 启动 tokio runtime 线程（worker=2 足够：IO + follow 流）。
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::sync_channel(4096);
        let runtime = std::sync::Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("tokio runtime build"),
        );
        let rt = runtime.clone();
        let handle = std::thread::Builder::new()
            .name("tokio-runtime".into())
            .spawn(move || rt.block_on(std::future::pending::<()>()))
            .expect("spawn tokio thread");
        Self {
            runtime,
            events: rx,
            tx,
            _handle: handle,
        }
    }

    /// 把 future 提交 runtime 执行。
    pub fn spawn_on<F>(&self, fut: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        self.runtime.spawn(fut);
    }

    /// 非阻塞获取事件发送端（供 tokio 任务投递）。
    #[must_use]
    pub fn sender(&self) -> SyncSender<AppEvent> {
        self.tx.clone()
    }

    /// egui 每帧调用：非阻塞收取全部待处理事件。
    pub fn poll(&self) -> Vec<AppEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.events.try_recv() {
            if matches!(ev, AppEvent::Notice(_) | AppEvent::Error(_)) {
                // notice 类只保留最新一条（防刷屏），其余保留
                if let Some(last) = out.last_mut() {
                    if matches!(last, AppEvent::Notice(_) | AppEvent::Error(_)) {
                        *last = ev;
                        continue;
                    }
                }
            }
            out.push(ev);
        }
        // TryRecvError::Disconnected 忽略（runtime 关闭时）
        let _ = self.events.try_recv();
        out
    }
}

/// 会话清单（RPC JSON → 结构化）。
#[must_use]
pub fn parse_sessions(value: &serde_json::Value) -> Vec<SessionSummary> {
    let mut items: Vec<SessionSummary> = value
        .get("items")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    Some(SessionSummary {
                        session_id: s.get("sessionId")?.as_str()?.to_string(),
                        cwd: s
                            .get("cwd")
                            .and_then(serde_json::Value::as_str)
                            .map(String::from),
                        running: s
                            .get("running")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false),
                        blank: s
                            .get("blank")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false),
                        agent_preset: s
                            .get("agentPreset")
                            .and_then(serde_json::Value::as_str)
                            .map(String::from),
                        updated_at: s.get("updatedAt").and_then(serde_json::Value::as_u64),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    // running 置顶 + updatedAt 降序
    items.sort_by(|a, b| {
        b.running
            .cmp(&a.running)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
    items
}

/// goals/get 响应 → GoalSummary。
#[must_use]
pub fn parse_goal(value: &serde_json::Value) -> Option<GoalSummary> {
    let g = value.get("goal").unwrap_or(value);
    let objective = g.get("objective")?.as_str()?.to_string();
    Some(GoalSummary {
        objective,
        phase: g
            .get("phase")
            .and_then(serde_json::Value::as_str)
            .map(String::from),
        rounds_started: g.get("roundsStarted").and_then(serde_json::Value::as_i64),
        goal_id: g.get("id").and_then(serde_json::Value::as_str).map(String::from),
        revision: g.get("revision").and_then(serde_json::Value::as_u64),
    })
}

/// skills/list 响应 → 技能清单（items 数组或裸数组，条目字段容错）。
#[must_use]
pub fn parse_skills(value: &serde_json::Value) -> Vec<SkillSummary> {
    let arr = value
        .get("items")
        .and_then(serde_json::Value::as_array)
        .or_else(|| value.get("skills").and_then(serde_json::Value::as_array))
        .or_else(|| value.as_array())
        .cloned()
        .unwrap_or_default();
    arr.iter()
        .filter_map(|s| {
            let name = s
                .get("name")
                .or_else(|| s.get("id"))
                .and_then(serde_json::Value::as_str)?
                .to_string();
            Some(SkillSummary {
                name,
                loaded: s
                    .get("loaded")
                    .or_else(|| s.get("enabled"))
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                description: s
                    .get("description")
                    .and_then(serde_json::Value::as_str)
                    .map(String::from),
            })
        })
        .collect()
}

/// job/list 响应 → 任务清单（items 数组或裸数组，条目字段容错）。
#[must_use]
pub fn parse_jobs(value: &serde_json::Value) -> Vec<JobSummary> {
    let arr = value
        .get("items")
        .and_then(serde_json::Value::as_array)
        .or_else(|| value.get("jobs").and_then(serde_json::Value::as_array))
        .or_else(|| value.as_array())
        .cloned()
        .unwrap_or_default();
    arr.iter()
        .filter_map(|j| {
            let job_id = j
                .get("jobId")
                .or_else(|| j.get("id"))
                .and_then(serde_json::Value::as_str)?
                .to_string();
            Some(JobSummary {
                job_id,
                kind: j
                    .get("kind")
                    .or_else(|| j.get("type"))
                    .and_then(serde_json::Value::as_str)
                    .map(String::from),
                state: j
                    .get("state")
                    .or_else(|| j.get("status"))
                    .and_then(serde_json::Value::as_str)
                    .map(String::from),
            })
        })
        .collect()
}

/// workspace/follow baseline 帧 → (工作区清单, 归档会话 id, 置顶会话 id)。
#[must_use]
pub fn parse_workspace_baseline(
    value: &serde_json::Value,
) -> (Vec<WorkspaceSummary>, Vec<String>, Vec<String>) {
    let v = value.get("value").unwrap_or(value);
    let items = v
        .get("items")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|w| {
                    Some(WorkspaceSummary {
                        workspace_id: w.get("workspaceId")?.as_str()?.to_string(),
                        path: w
                            .get("path")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("?")
                            .to_string(),
                        title: w
                            .get("title")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("?")
                            .to_string(),
                        session_ids: w
                            .get("sessionIds")
                            .and_then(serde_json::Value::as_array)
                            .map(|s| {
                                s.iter()
                                    .filter_map(serde_json::Value::as_str)
                                    .map(String::from)
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let ids = |k: &str| {
        v.get(k)
            .and_then(serde_json::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default()
    };
    (items, ids("archivedSessionIds"), ids("pinnedSessionIds"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_sessions_running_first_and_fields() {
        let v = json!({"items": [
            {"sessionId": "s1", "cwd": "/a", "running": false, "blank": true, "updatedAt": 1},
            {"sessionId": "s2", "cwd": "/b", "running": true, "blank": false, "updatedAt": 2, "agentPreset": "ptc"}
        ]});
        let items = parse_sessions(&v);
        assert_eq!(items.len(), 2);
        assert!(items[0].running, "running 应置顶");
        assert_eq!(items[0].session_id, "s2");
        assert_eq!(items[0].agent_preset.as_deref(), Some("ptc"));
        assert!(items[1].blank);
    }

    #[test]
    fn parse_goal_extracts_objective() {
        let v = json!({"goal": {"objective": "改造", "phase": "active", "roundsStarted": 21}});
        let g = parse_goal(&v).expect("goal");
        assert_eq!(g.objective, "改造");
        assert_eq!(g.rounds_started, Some(21));
    }

    #[test]
    fn parse_goal_direct_shape() {
        let v = json!({"objective": "x", "phase": "p"});
        let g = parse_goal(&v).expect("goal");
        assert_eq!(g.objective, "x");
    }

    #[test]
    fn parse_skills_items_shape() {
        let v = json!({"items": [
            {"name": "graphflow", "loaded": true, "description": "图谱编排"},
            {"name": "todo", "enabled": false}
        ]});
        let sk = parse_skills(&v);
        assert_eq!(sk.len(), 2);
        assert_eq!(sk[0].name, "graphflow");
        assert!(sk[0].loaded);
        assert_eq!(sk[0].description.as_deref(), Some("图谱编排"));
        assert!(!sk[1].loaded, "enabled=false 应映射 loaded=false");
    }

    #[test]
    fn parse_skills_bare_array_and_missing_fields() {
        let v = json!([{"id": "s1"}, {}]);
        let sk = parse_skills(&v);
        assert_eq!(sk.len(), 1, "无 name/id 的条目应跳过");
        assert_eq!(sk[0].name, "s1");
        assert!(!sk[0].loaded);
    }

    #[test]
    fn parse_jobs_items_shape() {
        let v = json!({"jobs": [
            {"jobId": "j1", "kind": "goal-round", "state": "running"},
            {"id": "j2", "status": "done"}
        ]});
        let jobs = parse_jobs(&v);
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].job_id, "j1");
        assert_eq!(jobs[0].kind.as_deref(), Some("goal-round"));
        assert_eq!(jobs[1].state.as_deref(), Some("done"));
    }

    #[test]
    fn parse_workspace_baseline_items() {
        let v = json!({"type": "baseline", "value": {
            "items": [
                {"workspaceId": "w1", "path": "/home/wsc/wsc/sci", "title": "sci", "sessionIds": ["s1", "s2"], "createdAt": "x", "updatedAt": "y"},
                {"workspaceId": "w2", "path": "/a", "title": "a", "sessionIds": []}
            ],
            "archivedSessionIds": ["s9"],
            "pinnedSessionIds": ["s1"]
        }});
        let (items, archived, pinned) = parse_workspace_baseline(&v);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "sci");
        assert_eq!(items[0].session_ids.len(), 2);
        assert_eq!(archived, vec!["s9"]);
        assert_eq!(pinned, vec!["s1"]);
    }

    #[test]
    fn parse_workspace_baseline_direct_value() {
        let v = json!({"items": [], "archivedSessionIds": [], "pinnedSessionIds": []});
        let (items, _, _) = parse_workspace_baseline(&v);
        assert!(items.is_empty());
    }
}
