//! dsh-core — 会话状态机/事件折叠/投影/裁剪（纯逻辑，零 IO，全可测）。
//!
//! 输入：dsh 0.3 会话事件（session/events 分页 + follow 流增量）。
//! 输出：ConversationView（消息列表/流式草稿/回合状态/HUD 数据）。
//! 内存纪律：折叠消息上限 `MAX_FOLDED_MESSAGES`，超限丢弃最旧（环形语义）。

use serde_json::Value;

/// 折叠消息上限（内存纪律：长会话防膨胀，对照 web host 3GB 教训）。
pub const MAX_FOLDED_MESSAGES: usize = 5000;

/// 折叠后的会话视图（egui 渲染消费）。
#[derive(Debug, Default, Clone)]
pub struct ConversationView {
    pub messages: Vec<MessageView>,
    /// 流式草稿（assistant 未落定文本，逐 chunk 累积）
    pub streaming_text: String,
    /// 当前回合是否进行中
    pub running: bool,
    /// 最近 turn/end 的 seq（判据：只认越过基线的新 turn/end）
    pub last_turn_end_seq: Option<i64>,
    /// 最新模型名（request/header 事件）
    pub model: Option<String>,
    /// 最新上下文窗（request/context 事件）
    pub context_window: Option<u64>,
    /// 事件游标（follow 分页用）
    pub cursor: i64,
    /// 待审批（approval/asked → decided 移除）
    pub pending_approvals: Vec<ApprovalView>,
    /// 待提问（question 事件）
    pub pending_questions: Vec<QuestionView>,
    /// 子代理描述（subagent/descriptor 事件）
    pub subagents: Vec<SubagentView>,
    /// 专家团成员（team/member 事件）
    pub team_members: Vec<TeamMemberView>,
    /// 专家团任务（team/task 事件）
    pub team_tasks: Vec<TeamTaskView>,
    /// 专家团启用（team/mode 事件）
    pub team_enabled: bool,
}

/// 专家团成员快照（team/member data.member）。
#[derive(Debug, Clone, PartialEq)]
pub struct TeamMemberView {
    pub id: String,
    pub name: String,
    pub phase: Option<String>,
    pub provider: Option<String>,
    pub error: Option<String>,
}

/// 专家团任务快照（team/task data.task）。
#[derive(Debug, Clone, PartialEq)]
pub struct TeamTaskView {
    pub id: String,
    pub subject: String,
    pub status: Option<String>,
    pub owner_name: Option<String>,
}

/// 待审批项（0.3 会话事件 approval/asked data）。
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalView {
    pub id: String,
    pub tool_name: String,
    pub reason: Option<String>,
}

/// 待提问项（ask-user question 事件 data 容错形态）。
#[derive(Debug, Clone, PartialEq)]
pub struct QuestionView {
    pub id: String,
    pub text: String,
}

/// 子代理摘要（subagent/descriptor 事件 data）。
#[derive(Debug, Clone, PartialEq)]
pub struct SubagentView {
    pub id: String,
    pub label: String,
    pub state: Option<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct MessageView {
    pub seq: i64,
    pub role: String,
    pub text: String,
    /// 工具调用名（tool/call 消息）
    pub tool_name: Option<String>,
    /// 工具参数摘要（tool/call）
    pub tool_args: Option<String>,
    /// 工具结果文本（tool/result）
    pub tool_result: Option<String>,
    /// 注入上下文（弱化显示）
    pub injected: bool,
}

/// 折叠器：吃 0.3 事件，产出视图。
#[derive(Debug, Default)]
pub struct Folder {
    view: ConversationView,
    /// 流式块缓冲（index → {type,text}，对齐 web 端 #applyChunk 语义）
    draft_blocks: std::collections::BTreeMap<i64, serde_json::Value>,
}

impl Folder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 当前视图快照。
    #[must_use]
    pub fn view(&self) -> &ConversationView {
        &self.view
    }

    /// 应用一个 0.3 会话事件（来自 session/events 分页或 follow 流增量）。
    pub fn apply_event(&mut self, event: &Value) {
        let etype = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let seq = event
            .get("seq")
            .and_then(Value::as_i64)
            .unwrap_or_else(|| self.view.cursor);
        if seq > self.view.cursor {
            self.view.cursor = seq;
        }
        let data = event.get("data").cloned().unwrap_or(Value::Null);

        match etype.as_str() {
            "turn/start" => {
                self.view.running = true;
            }
            "turn/end" => {
                self.view.running = false;
                self.view.last_turn_end_seq = Some(seq);
                self.view.streaming_text.clear();
                self.draft_blocks.clear();
            }
            "request/header" => {
                if let Some(m) = data.pointer("/message/model/id").and_then(Value::as_str) {
                    self.view.model = Some(m.to_string());
                }
            }
            "request/context" => {
                if let Some(w) = data.pointer("/contextWindow").and_then(Value::as_u64) {
                    self.view.context_window = Some(w);
                }
            }
            // P-approval（0.3 会话事件流）：approval/asked 入队，approval/decided 出队
            "approval/asked" => {
                let id = data
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !id.is_empty() {
                    let av = ApprovalView {
                        id: id.clone(),
                        tool_name: data
                            .get("toolName")
                            .and_then(Value::as_str)
                            .unwrap_or("?")
                            .to_string(),
                        reason: data
                            .get("reason")
                            .and_then(Value::as_str)
                            .map(String::from),
                    };
                    if !self
                        .view
                        .pending_approvals
                        .iter()
                        .any(|a| a.id == id)
                    {
                        self.view.pending_approvals.push(av);
                    }
                }
            }
            "approval/decided" => {
                let id = data.get("id").and_then(Value::as_str).unwrap_or("");
                self.view
                    .pending_approvals
                    .retain(|a| a.id != id);
            }
            // 待提问（ask-user tool 的 question 形态容错：id+text/question）
            "question/asked" => {
                let id = data
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let text = data
                    .get("text")
                    .or_else(|| data.get("question"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !id.is_empty() && !text.is_empty() {
                    self.view
                        .pending_questions
                        .push(QuestionView { id, text });
                }
            }
            "question/answered" | "question/decided" => {
                let id = data.get("id").and_then(Value::as_str).unwrap_or("");
                self.view
                    .pending_questions
                    .retain(|q| q.id != id);
            }
            // 专家团（team/* 事件）：member/task upsert、mode 开关
            "team/mode" => {
                self.view.team_enabled = data
                    .get("enabled")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
            }
            "team/member" => {
                let m = data.get("member").unwrap_or(&data);
                let id = m
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !id.is_empty() {
                    let mv = TeamMemberView {
                        name: m
                            .get("name")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("?")
                            .to_string(),
                        phase: m
                            .get("phase")
                            .and_then(serde_json::Value::as_str)
                            .map(String::from),
                        provider: m
                            .get("provider")
                            .and_then(serde_json::Value::as_str)
                            .map(String::from),
                        error: m.get("error").and_then(serde_json::Value::as_str).map(String::from),
                        id,
                    };
                    match self
                        .view
                        .team_members
                        .iter_mut()
                        .find(|x| x.id == mv.id)
                    {
                        Some(existing) => *existing = mv,
                        None => self.view.team_members.push(mv),
                    }
                }
            }
            "team/task" => {
                let task = data.get("task").unwrap_or(&data);
                let id = task
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let status = task
                    .get("status")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !id.is_empty() {
                    // deleted 任务出队
                    if status == "deleted" {
                        self.view.team_tasks.retain(|x| x.id != id);
                    } else {
                        let tv = TeamTaskView {
                            subject: task
                                .get("subject")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("?")
                                .to_string(),
                            status: if status.is_empty() { None } else { Some(status) },
                            owner_name: task
                                .get("ownerName")
                                .and_then(serde_json::Value::as_str)
                                .map(String::from),
                            id,
                        };
                        match self
                            .view
                            .team_tasks
                            .iter_mut()
                            .find(|x| x.id == tv.id)
                        {
                            Some(existing) => *existing = tv,
                            None => self.view.team_tasks.push(tv),
                        }
                    }
                }
            }
            // 子代理描述（subagent/descriptor 事件 data 容错：id/agentId + label/name）
            "subagent/descriptor" | "subagent/catalog" => {
                let id = data
                    .get("id")
                    .or_else(|| data.get("agentId"))
                    .or_else(|| data.get("sessionId"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !id.is_empty() {
                    let sv = SubagentView {
                        label: data
                            .get("label")
                            .or_else(|| data.get("name"))
                            .or_else(|| data.get("cwd"))
                            .and_then(Value::as_str)
                            .unwrap_or(&id)
                            .to_string(),
                        state: data
                            .get("state")
                            .or_else(|| data.get("status"))
                            .and_then(Value::as_str)
                            .map(String::from),
                        id: id.clone(),
                    };
                    match self
                        .view
                        .subagents
                        .iter_mut()
                        .find(|s| s.id == id)
                    {
                        Some(existing) => *existing = sv,
                        None => self.view.subagents.push(sv),
                    }
                }
            }
            "user/message" | "assistant/message" => {
                let role = if etype == "user/message" {
                    "user"
                } else {
                    "assistant"
                }
                .to_string();
                let text = extract_text(&data);
                self.push_message(MessageView {
                    seq,
                    role,
                    text,
                    ..MessageView::default()
                });
            }
            "tool/call" => {
                let name = data
                    .pointer("/message/name")
                    .and_then(Value::as_str)
                    .unwrap_or("?")
                    .to_string();
                let args = data
                    .pointer("/message/arguments")
                    .map(|a| a.to_string())
                    .unwrap_or_default();
                self.push_message(MessageView {
                    seq,
                    role: "tool".into(),
                    text: String::new(),
                    tool_name: Some(name),
                    tool_args: Some(args),
                    tool_result: None,
                    injected: false,
                });
            }
            "tool/result" => {
                // 结果归属最近一条 tool/call（同 seq 邻域）
                let result_text = extract_text(&data);
                if let Some(last) = self
                    .view
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| m.role == "tool")
                {
                    last.tool_result = Some(result_text);
                }
            }
            _ => {}
        }
    }

    /// 应用 assistant 流式 chunk（follow 流的 assistant-stream 帧）。
    /// chunk 形态与 web 端 #applyChunk 同构：block-start/text-delta/reasoning-delta/tool-call-delta/block-end。
    pub fn apply_chunk(&mut self, chunk: &Value) {
        // 兼容两种形态：wire 帧 {type:"chunk", chunk:{...}} 与裸内层 {...}
        let inner = match chunk.get("chunk") {
            Some(v) if v.is_object() => v.clone(),
            _ => chunk.clone(),
        };
        let ctype = inner
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let index = inner.get("index").and_then(Value::as_i64).unwrap_or(0);
        match ctype.as_str() {
            "block-start" => {
                let block_type = chunk
                    .get("blockType")
                    .and_then(Value::as_str)
                    .unwrap_or("text")
                    .to_string();
                self.draft_blocks
                    .insert(index, serde_json::json!({ "type": block_type, "text": "" }));
            }
            "text-delta" | "reasoning-delta" => {
                let delta = inner
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let entry = self
                    .draft_blocks
                    .entry(index)
                    .or_insert_with(|| serde_json::json!({ "type": "text", "text": "" }));
                let cur = entry
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                entry["text"] = serde_json::Value::String(cur + &delta);
            }
            "block-end" => {}
            "tool-call-delta" => {
                let entry = self
                    .draft_blocks
                    .entry(index)
                    .or_insert_with(|| serde_json::json!({ "type": "tool-call", "text": "" }));
                if let Some(name) = inner.get("name").and_then(Value::as_str) {
                    entry["name"] = serde_json::Value::String(name.to_string());
                }
                if let Some(args_delta) = inner.get("argumentsDelta").and_then(Value::as_str) {
                    let cur = entry
                        .get("arguments")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    entry["arguments"] = serde_json::Value::String(cur + args_delta);
                }
            }
            "finish" => {}
            _ => {}
        }
        self.view.streaming_text = self.draft_text();
        self.view.running = true;
    }

    /// 应用一页 session/events 分页响应（web 端 history 轮询兜底同构）。
    pub fn apply_page(&mut self, page: &Value) {
        for record in page
            .get("records")
            .and_then(Value::as_array)
            .unwrap_or(&vec![])
        {
            if let Some(event) = record.get("event") {
                self.apply_event(event);
            }
        }
        if let Some(cursor) = page.get("cursor").and_then(Value::as_i64) {
            if cursor > self.view.cursor {
                self.view.cursor = cursor;
            }
        }
    }

    /// 应用一个 0.3 follow 流 value 帧（snapshot/assistant-stream/event…）。
    pub fn apply_frame(&mut self, value: &Value) {
        let vtype = value.get("type").and_then(Value::as_str).unwrap_or("");
        match vtype {
            "snapshot" => {
                for record in value
                    .get("records")
                    .and_then(Value::as_array)
                    .unwrap_or(&vec![])
                {
                    if let Some(event) = record.get("event") {
                        self.apply_event(event);
                    }
                }
                if let Some(cursor) = value.get("cursor").and_then(Value::as_i64) {
                    self.view.cursor = cursor;
                }
            }
            "assistant-stream" => {
                if let Some(frame) = value.get("frame") {
                    self.apply_chunk(frame);
                }
            }
            "event" => {
                if let Some(event) = value.get("event") {
                    self.apply_event(event);
                }
            }
            _ => {}
        }
    }

    /// 流式草稿正文（按 block 顺序拼接文本块）。
    #[must_use]
    pub fn draft_text(&self) -> String {
        self.draft_blocks
            .values()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("")
    }

    fn push_message(&mut self, msg: MessageView) {
        self.view.messages.push(msg);
        if self.view.messages.len() > MAX_FOLDED_MESSAGES {
            let excess = self.view.messages.len() - MAX_FOLDED_MESSAGES;
            self.view.messages.drain(0..excess);
        }
    }
}

/// 从消息 data 提取纯文本（content[].type=="text" 拼接；弱化注入上下文）。
#[must_use]
fn extract_text(data: &Value) -> String {
    let content = data
        .pointer("/message/content")
        .or_else(|| data.get("content"));
    match content {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn approval_asked_decided_lifecycle() {
        let mut f = Folder::new();
        f.apply_event(&json!({"type":"approval/asked","seq":10,"data":{"id":"ap1","toolName":"bash","reason":"rm 命令"}}));
        f.apply_event(&json!({"type":"approval/asked","seq":11,"data":{"id":"ap2","toolName":"write"}}));
        assert_eq!(f.view().pending_approvals.len(), 2);
        assert_eq!(f.view().pending_approvals[0].tool_name, "bash");
        assert_eq!(f.view().pending_approvals[0].reason.as_deref(), Some("rm 命令"));
        // 重复 asked 不重复入队
        f.apply_event(&json!({"type":"approval/asked","seq":12,"data":{"id":"ap1","toolName":"bash"}}));
        assert_eq!(f.view().pending_approvals.len(), 2);
        // decided 出队
        f.apply_event(&json!({"type":"approval/decided","seq":13,"data":{"id":"ap1","outcome":"approved"}}));
        assert_eq!(f.view().pending_approvals.len(), 1);
        assert_eq!(f.view().pending_approvals[0].id, "ap2");
    }

    #[test]
    fn question_lifecycle() {
        let mut f = Folder::new();
        f.apply_event(&json!({"type":"question/asked","seq":20,"data":{"id":"q1","text":"选 A 还是 B？"}}));
        assert_eq!(f.view().pending_questions.len(), 1);
        assert_eq!(f.view().pending_questions[0].text, "选 A 还是 B？");
        f.apply_event(&json!({"type":"question/answered","seq":21,"data":{"id":"q1"}}));
        assert!(f.view().pending_questions.is_empty());
    }

    #[test]
    fn team_member_task_lifecycle() {
        let mut f = Folder::new();
        f.apply_event(&json!({"type":"team/mode","seq":40,"data":{"enabled":true}}));
        assert!(f.view().team_enabled);
        f.apply_event(&json!({"type":"team/member","seq":41,"data":{"version":2,"teamId":"t","member":{"id":"lead","name":"orchestrator","provider":"magpie","phase":"active"}}}));
        f.apply_event(&json!({"type":"team/member","seq":42,"data":{"member":{"id":"w1","name":"explorer","phase":"done"}}}));
        assert_eq!(f.view().team_members.len(), 2);
        assert_eq!(f.view().team_members[0].name, "orchestrator");
        f.apply_event(&json!({"type":"team/task","seq":43,"data":{"task":{"id":"k1","subject":"实现 X","status":"in_progress","ownerName":"orchestrator"}}}));
        f.apply_event(&json!({"type":"team/task","seq":44,"data":{"task":{"id":"k1","revision":2,"subject":"实现 X","status":"completed"}}}));
        assert_eq!(f.view().team_tasks.len(), 1);
        assert_eq!(f.view().team_tasks[0].status.as_deref(), Some("completed"));
        // deleted 出队
        f.apply_event(&json!({"type":"team/task","seq":45,"data":{"task":{"id":"k1","status":"deleted"}}}));
        assert!(f.view().team_tasks.is_empty());
    }

    #[test]
    fn subagent_descriptor_upsert() {
        let mut f = Folder::new();
        f.apply_event(&json!({"type":"subagent/descriptor","seq":30,"data":{"agentId":"sa1","label":"explorer","state":"running"}}));
        assert_eq!(f.view().subagents.len(), 1);
        assert_eq!(f.view().subagents[0].label, "explorer");
        assert_eq!(f.view().subagents[0].state.as_deref(), Some("running"));
        // 同 id 更新（upsert）
        f.apply_event(&json!({"type":"subagent/descriptor","seq":31,"data":{"agentId":"sa1","label":"explorer","state":"done"}}));
        assert_eq!(f.view().subagents.len(), 1);
        assert_eq!(f.view().subagents[0].state.as_deref(), Some("done"));
    }

    #[test]
    fn turn_lifecycle_and_messages() {
        let mut f = Folder::new();
        f.apply_event(&json!({"type":"turn/start","seq":1,"data":{}}));
        assert!(f.view().running);
        f.apply_event(&json!({"type":"user/message","seq":2,"data":{"message":{"content":[{"type":"text","text":"你好"}]}}}));
        f.apply_event(&json!({"type":"assistant/message","seq":3,"data":{"message":{"content":[{"type":"text","text":"正常"}]}}}));
        f.apply_event(&json!({"type":"turn/end","seq":4,"data":{}}));
        let v = f.view();
        assert!(!v.running);
        assert_eq!(v.last_turn_end_seq, Some(4));
        assert_eq!(v.messages.len(), 2);
        assert_eq!(v.messages[0].text, "你好");
        assert_eq!(v.messages[1].text, "正常");
    }

    #[test]
    fn streaming_chunks_accumulate_into_draft() {
        let mut f = Folder::new();
        f.apply_chunk(&json!({"type":"block-start","index":0,"blockType":"text"}));
        f.apply_chunk(
            &json!({"type":"chunk","index":0,"chunk":{"type":"text-delta","text":"流式"}}),
        );
        assert_eq!(f.draft_text(), "流式");
        f.apply_chunk(
            &json!({"type":"chunk","index":0,"chunk":{"type":"text-delta","text":"回复"}}),
        );
        assert_eq!(f.draft_text(), "流式回复");
    }

    #[test]
    fn message_cap_enforces_memory_discipline() {
        let mut f = Folder::new();
        for i in 0..(MAX_FOLDED_MESSAGES + 100) {
            f.apply_event(&json!({"type":"user/message","seq":i,"data":{"message":{"content":[{"type":"text","text":i.to_string()}]}}}));
        }
        assert_eq!(
            f.view().messages.len(),
            MAX_FOLDED_MESSAGES,
            "超限应裁剪最旧"
        );
    }

    #[test]
    fn tool_call_result_pairing() {
        let mut f = Folder::new();
        f.apply_event(&json!({"type":"tool/call","seq":10,"data":{"message":{"name":"bash","arguments":"{\"cmd\":\"ls\"}"}}}));
        f.apply_event(&json!({"type":"tool/result","seq":11,"data":{"message":{"content":[{"type":"text","text":"file1"}]}}}));
        let v = f.view();
        assert_eq!(v.messages[0].tool_name.as_deref(), Some("bash"));
        assert_eq!(v.messages[0].tool_result.as_deref(), Some("file1"));
    }

    #[test]
    fn model_and_context_from_header_events() {
        let mut f = Folder::new();
        f.apply_event(
            &json!({"type":"request/header","seq":1,"data":{"message":{"model":{"id":"glm-5"}}}}),
        );
        f.apply_event(&json!({"type":"request/context","seq":2,"data":{"contextWindow":1000000}}));
        assert_eq!(f.view().model.as_deref(), Some("glm-5"));
        assert_eq!(f.view().context_window, Some(1000000));
    }
}

#[cfg(test)]
mod page_tests {
    use super::*;
    use serde_json::json;

    /// apply_page：0.3 session/events 分页响应 → 逐事件折叠（web 端轮询兜底同构）。
    #[test]
    fn apply_page_folds_records() {
        let mut f = Folder::new();
        let page = json!({
            "records": [
                {"type": "event", "event": {"type": "user/message", "seq": 5, "data": {"message": {"content": [{"type": "text", "text": "q"}]}}}},
                {"type": "event", "event": {"type": "assistant/message", "seq": 6, "data": {"message": {"content": [{"type": "text", "text": "a"}]}}}},
                {"type": "event", "event": {"type": "turn/end", "seq": 7}}
            ],
            "cursor": 7,
            "hasMore": false
        });
        f.apply_page(&page);
        let v = f.view();
        assert_eq!(v.messages.len(), 2);
        assert_eq!(v.messages[0].text, "q");
        assert_eq!(v.messages[1].text, "a");
        assert_eq!(v.cursor, 7);
        assert!(!v.running);
    }

    #[test]
    fn apply_page_empty_is_noop() {
        let mut f = Folder::new();
        f.apply_page(&json!({"records": [], "cursor": 0}));
        assert_eq!(f.view().messages.len(), 0);
    }
}
