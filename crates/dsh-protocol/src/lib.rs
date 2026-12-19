//! dsh-protocol — dsh 0.3 typert gateway 协议类型（零 IO）。
//!
//! 信封与方法表（实测自 dsh 0.3.0-rc.3，2026-12-18）：
//! - HTTP: `POST /api/<channel>/<endpoint>`，body=`ClientRequest{type,rpcId,method,payload:{args}}`
//! - 响应: `ServerResponse{type,rpcId,result:{ok,value|error}}`
//! - descriptor 形态：包裹型（args:{request|_request: 业务}）与扁平型（args:{agentId:...}）
//! - mux: WS `/api/remote.mux`，帧 open/item/error/cancel

use serde::{Deserialize, Serialize};

pub const REMOTE_MUX_PATH: &str = "/api/remote.mux";

/// 客户端请求信封（HTTP 与 mux 上行同构）。
#[derive(Debug, Clone, Serialize)]
pub struct ClientRequest {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "rpcId")]
    pub rpc_id: String,
    pub method: String,
    pub payload: RequestPayload,
}

/// 0.3 的 payload 形态：恒为 `{ args: {...} }`；`args` 内字段名由方法 descriptor 决定。
#[derive(Debug, Clone, Serialize)]
pub struct RequestPayload {
    pub args: serde_json::Value,
}

/// 服务端响应信封。
#[derive(Debug, Clone, Deserialize)]
pub struct ServerResponse {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "rpcId")]
    pub rpc_id: String,
    pub result: RpcResult,
}

/// RPC 结果：ok 携带 value，失败携带结构化错误。
#[derive(Debug, Clone, Deserialize)]
pub struct RpcResult {
    pub ok: bool,
    #[serde(default)]
    pub value: serde_json::Value,
    #[serde(default)]
    pub error: Option<GatewayError>,
}

/// 网关结构化错误（gateway/*）。
#[derive(Debug, Clone, Deserialize, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {message}")]
pub struct GatewayError {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: serde_json::Value,
}

/// mux 帧类型（服务端 → 客户端）。
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MuxServerFrame {
    /// 流数据帧：value 为 endpoint 的产出（snapshot/assistant-stream/event…）。
    Item {
        #[serde(rename = "streamId")]
        stream_id: String,
        value: serde_json::Value,
    },
    /// 流错误帧。
    Error {
        #[serde(rename = "streamId")]
        stream_id: String,
        error: GatewayError,
    },
}

/// 客户端 → 服务端 mux 帧。
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MuxClientFrame {
    Open {
        #[serde(rename = "streamId")]
        stream_id: String,
        endpoint: String,
        payload: RequestPayload,
    },
    Cancel {
        #[serde(rename = "streamId")]
        stream_id: String,
    },
}

/// 已实测的 0.3 方法 descriptor 形态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgsShape {
    /// `args.request = 业务参数`（create/prompt/cancel/events/follow…）
    Request,
    /// `args._request = {}`（list）
    UnderscoreRequest,
    /// `args = 业务参数`（扁平：goals/get 的 agentId 等）
    Flat,
    /// 无参数
    Empty,
}

/// 方法表：方法名 → (路径端点, descriptor 形态)。
pub fn method_spec(method: &str) -> Option<(&'static str, ArgsShape)> {
    Some(match method {
        "session.create" => ("session/create", ArgsShape::Request),
        "session.list" => ("session/list", ArgsShape::UnderscoreRequest),
        "session.prompt" => ("session/prompt", ArgsShape::Request),
        "session.cancel" => ("session/cancel", ArgsShape::Request),
        "session.events" => ("session/events", ArgsShape::Request),
        "session.follow" => ("session/follow", ArgsShape::Request),
        "session.fork" => ("session/fork", ArgsShape::Request),
        "session.rename" => ("session/rename", ArgsShape::Request),
        "session.search" => ("session/search", ArgsShape::Request),
        "session.selectModel" => ("session/selectModel", ArgsShape::Request),
        "session.page" => ("session/page", ArgsShape::Request),
        "goals.get" => ("goals/get", ArgsShape::Flat),
        "goals.edit" => ("goals/edit", ArgsShape::Flat),
        // pause/resume/clear 需 goal ref（goals/get 响应的 id 字段）——args 形态由调用方构造
        "goals.pause" => ("goals/pause", ArgsShape::Flat),
        "goals.resume" => ("goals/resume", ArgsShape::Flat),
        "goals.clear" => ("goals/clear", ArgsShape::Flat),
        "workspace.create" => ("workspace/create", ArgsShape::Request),
        "workspace.rename" => ("workspace/rename", ArgsShape::Request),
        "workspace.delete" => ("workspace/delete", ArgsShape::Request),
        "workspace.archiveSession" => ("workspace/archiveSession", ArgsShape::Request),
        "workspace.unarchiveSession" => ("workspace/unarchiveSession", ArgsShape::Request),
        "workspace.pinSession" => ("workspace/pinSession", ArgsShape::Request),
        "workspace.unpinSession" => ("workspace/unpinSession", ArgsShape::Request),
        "workspace.insertSessionBefore" => ("workspace/insertSessionBefore", ArgsShape::Request),
        "workspace.insertBefore" => ("workspace/insertBefore", ArgsShape::Request),
        "workspace.createDirectory" => ("workspace/createDirectory", ArgsShape::Request),
        "workspace.archiveAllSessions" => ("workspace/archiveAllSessions", ArgsShape::Request),
        "workspace.initializeDefault" => ("workspace/initializeDefault", ArgsShape::UnderscoreRequest),
        "skills.list" => ("skills/list", ArgsShape::UnderscoreRequest),
        "skills.load" => ("skills/load", ArgsShape::Request),
        "skills.unload" => ("skills/unload", ArgsShape::Request),
        "job.list" => ("job/list", ArgsShape::UnderscoreRequest),
        "job.kill" => ("job/kill", ArgsShape::Request),
        _ => return None,
    })
}

/// 构造 ClientRequest（按方法表自动包 args）。
#[must_use]
pub fn client_request(
    rpc_id: &str,
    method: &str,
    business: serde_json::Value,
) -> Option<ClientRequest> {
    let (endpoint, shape) = method_spec(method)?;
    let args = match shape {
        ArgsShape::Request => serde_json::json!({ "request": business }),
        ArgsShape::UnderscoreRequest => serde_json::json!({ "_request": business }),
        ArgsShape::Flat => business,
        ArgsShape::Empty => serde_json::json!({}),
    };
    Some(ClientRequest {
        kind: "client-request".into(),
        rpc_id: rpc_id.into(),
        method: endpoint.into(),
        payload: RequestPayload { args },
    })
}

/// session/follow 的 open 帧 payload（实时视图数据源）。
#[must_use]
pub fn follow_open_payload(session_id: &str, assistant_stream: bool) -> RequestPayload {
    RequestPayload {
        args: serde_json::json!({
            "request": {
                "address": { "kind": "session", "sessionId": session_id },
                "assistantStream": assistant_stream
            }
        }),
    }
}

/// workspace/follow 的 open 帧 payload（0.3 descriptor：无参数）。
#[must_use]
pub fn workspace_follow_open_payload() -> RequestPayload {
    RequestPayload {
        args: serde_json::json!({}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn client_request_session_create_wraps_request_field() {
        let req =
            client_request("rpc-1", "session.create", json!({"cwd": "/x"})).expect("known method");
        assert_eq!(req.method, "session/create");
        assert_eq!(req.payload.args, json!({"request": {"cwd": "/x"}}));
    }

    #[test]
    fn client_request_session_list_uses_underscore_request() {
        let req = client_request("rpc-2", "session.list", json!({})).expect("known method");
        assert_eq!(req.payload.args, json!({"_request": {}}));
    }

    #[test]
    fn client_request_goals_get_is_flat() {
        let req = client_request("rpc-3", "goals.get", json!({"agentId": "session-a"}))
            .expect("known method");
        assert_eq!(req.payload.args, json!({"agentId": "session-a"}));
    }

    #[test]
    fn unknown_method_returns_none() {
        assert!(client_request("rpc-4", "nope.nope", json!({})).is_none());
    }

    #[test]
    fn follow_open_payload_has_address_and_assistant_stream() {
        let p = follow_open_payload("session-z", true);
        assert_eq!(
            p.args,
            json!({"request": {
                "address": {"kind": "session", "sessionId": "session-z"},
                "assistantStream": true
            }})
        );
    }

    #[test]
    fn mux_server_item_frame_deserializes() {
        let raw = r#"{"type":"item","streamId":"s1","value":{"type":"snapshot","cursor":3}}"#;
        let frame: MuxServerFrame = serde_json::from_str(raw).expect("parse");
        match frame {
            MuxServerFrame::Item { stream_id, value } => {
                assert_eq!(stream_id, "s1");
                assert_eq!(value["type"], "snapshot");
            }
            other => panic!("wrong frame: {other:?}"),
        }
    }
}

#[cfg(test)]
mod spec_tests {
    use super::*;

    #[test]
    fn goals_flat_family() {
        for m in [
            "goals.get",
            "goals.edit",
            "goals.pause",
            "goals.resume",
            "goals.clear",
        ] {
            let (ep, shape) = method_spec(m).unwrap_or_else(|| panic!("{m}"));
            assert!(ep.starts_with("goals/"));
            assert_eq!(shape, ArgsShape::Flat, "{m} 应为扁平型");
        }
    }

    #[test]
    fn session_request_family() {
        for m in [
            "session.create",
            "session.prompt",
            "session.cancel",
            "session.fork",
            "session.rename",
            "session.search",
        ] {
            let (_, shape) = method_spec(m).unwrap_or_else(|| panic!("{m}"));
            assert_eq!(shape, ArgsShape::Request, "{m} 应为包裹型");
        }
    }

    #[test]
    fn underscore_family() {
        for m in ["session.list", "skills.list", "job.list"] {
            let (_, shape) = method_spec(m).unwrap_or_else(|| panic!("{m}"));
            assert_eq!(shape, ArgsShape::UnderscoreRequest, "{m} 应为下划线型");
        }
    }
}
