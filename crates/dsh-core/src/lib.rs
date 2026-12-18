//! dsh-core — 会话状态机/事件折叠/投影/裁剪（纯逻辑，零 IO）。

/// 折叠后的会话视图（M3 实现 0.3 事件→视图模型）。
#[derive(Debug, Default, Clone)]
pub struct ConversationView {
    pub messages: Vec<MessageView>,
    pub streaming_text: String,
    pub running: bool,
}

#[derive(Debug, Default, Clone)]
pub struct MessageView {
    pub role: String,
    pub text: String,
}

/// 事件裁剪上限（内存纪律：长会话防膨胀）。
pub const MAX_FOLDED_MESSAGES: usize = 5000;
