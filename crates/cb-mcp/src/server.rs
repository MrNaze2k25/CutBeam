//! JSON-RPC 2.0 messages of the Model Context Protocol.
//!
//! Two generations are served: the stateless revision 2026-07-28, where each
//! request carries its version, and the earlier ones that start with
//! `initialize`.

use crate::tools::{self, Access};
use crate::workspace::SharedWorkspace;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::SystemTime;

pub(crate) const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
pub(crate) const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
pub(crate) const HEADER_MISMATCH: i64 = -32020;
const UNSUPPORTED_VERSION: i64 = -32022;

const JOURNAL_ENTRIES: usize = 500;
const INSTRUCTIONS: &str = "CutBeam prepares jobs for laser cutters. Lengths are millimetres, the origin is the lower left corner of the bed and Y points up. Shapes take the settings of their layer (L00 to L23); G1 and G2 are guides and are never burnt. Every edit can be reverted with undo.";

/// What agents may do. Reading is always possible while the server runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Permissions {
    pub edit: bool,
    /// Move the head and run jobs on the real machine.
    pub laser: bool,
}

impl Permissions {
    pub(crate) fn allows(self, access: Access) -> bool {
        match access {
            // Stopping is always safe.
            Access::Read | Access::Stop => true,
            Access::Edit => self.edit,
            Access::Laser => self.laser,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct JournalEntry {
    pub time: SystemTime,
    pub method: String,
    pub tool: Option<String>,
    pub ok: bool,
    pub detail: String,
}

type Listener = Box<dyn Fn() + Send + Sync>;

struct Inner {
    workspace: SharedWorkspace,
    permissions: RwLock<Permissions>,
    journal: Mutex<VecDeque<JournalEntry>>,
    /// Called after each message, to refresh the interface.
    listener: Option<Listener>,
}

/// Cheap to clone: all the copies share the same state.
#[derive(Clone)]
pub struct McpServer(Arc<Inner>);

struct Failure {
    code: i64,
    message: String,
    data: Option<Value>,
}

impl Failure {
    fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

pub(crate) fn error_message(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

impl McpServer {
    pub fn new(workspace: SharedWorkspace, permissions: Permissions) -> Self {
        Self::with_listener(workspace, permissions, None)
    }

    pub fn with_listener(
        workspace: SharedWorkspace,
        permissions: Permissions,
        listener: Option<Listener>,
    ) -> Self {
        Self(Arc::new(Inner {
            workspace,
            permissions: RwLock::new(permissions),
            journal: Mutex::default(),
            listener,
        }))
    }

    pub fn permissions(&self) -> Permissions {
        *self
            .0
            .permissions
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes effect on the next message.
    pub fn set_permissions(&self, permissions: Permissions) {
        *self
            .0
            .permissions
            .write()
            .unwrap_or_else(PoisonError::into_inner) = permissions;
    }

    /// Latest messages, oldest first.
    pub fn journal(&self) -> MutexGuard<'_, VecDeque<JournalEntry>> {
        self.0
            .journal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn record(&self, method: &str, tool: Option<String>, problem: Option<String>) {
        let mut journal = self.journal();
        if journal.len() >= JOURNAL_ENTRIES {
            journal.pop_front();
        }
        journal.push_back(JournalEntry {
            time: SystemTime::now(),
            method: method.chars().take(80).collect(),
            tool: tool.map(|t| t.chars().take(80).collect()),
            ok: problem.is_none(),
            detail: problem.unwrap_or_default().chars().take(300).collect(),
        });
        drop(journal);
        if let Some(listener) = &self.0.listener {
            listener();
        }
    }

    /// Answers one message. Notifications have no answer.
    pub fn handle_text(&self, text: &str) -> Option<String> {
        match serde_json::from_str::<Value>(text) {
            Ok(message) => self.handle(&message),
            Err(e) => Some(error_message(
                &Value::Null,
                PARSE_ERROR,
                &format!("parse error: {e}"),
            )),
        }
        .map(|v| v.to_string())
    }

    pub fn handle(&self, message: &Value) -> Option<Value> {
        let id = message.get("id").cloned();
        let valid_id = id.as_ref().is_none_or(|i| i.is_string() || i.is_number());
        let method = message.get("method").and_then(Value::as_str);
        let is_rpc = message.get("jsonrpc").and_then(Value::as_str) == Some("2.0");
        if method.is_none() && id.is_some() && is_rpc {
            // A response: this server never asks anything.
            return None;
        }
        let (Some(method), true, true) = (method, is_rpc, valid_id) else {
            self.record("?", None, Some("invalid request".into()));
            return Some(error_message(
                &Value::Null,
                INVALID_REQUEST,
                "invalid JSON-RPC 2.0 request",
            ));
        };
        let empty = Value::Object(Map::new());
        let params = message.get("params").unwrap_or(&empty);
        let tool = (method == "tools/call")
            .then(|| params.get("name").and_then(Value::as_str))
            .flatten()
            .map(str::to_owned);
        let Some(id) = id else {
            self.record(method, None, None);
            return None;
        };
        let result = self.dispatch(method, params);
        let problem = match &result {
            Err(e) => Some(e.message.clone()),
            Ok(r) if r.get("isError") == Some(&Value::Bool(true)) => Some(
                r.pointer("/content/0/text")
                    .and_then(Value::as_str)
                    .unwrap_or("error")
                    .to_owned(),
            ),
            Ok(_) => None,
        };
        self.record(method, tool, problem);
        Some(match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(e) => {
                let mut answer = error_message(&id, e.code, &e.message);
                if let Some(data) = e.data {
                    answer["error"]["data"] = data;
                }
                answer
            }
        })
    }

    fn dispatch(&self, method: &str, params: &Value) -> Result<Value, Failure> {
        let version = params
            .get("_meta")
            .and_then(|m| m.get(META_VERSION))
            .and_then(Value::as_str);
        if let Some(asked) = version
            && asked != MODERN
        {
            let supported: Vec<&str> = [MODERN].into_iter().chain(LEGACY).collect();
            return Err(Failure {
                code: UNSUPPORTED_VERSION,
                message: "Unsupported protocol version".into(),
                data: Some(json!({"supported": supported, "requested": asked})),
            });
        }
        let modern = version.is_some();
        let mut result = match method {
            "server/discover" => {
                let supported: Vec<&str> = [MODERN].into_iter().chain(LEGACY).collect();
                json!({
                    "supportedVersions": supported,
                    "capabilities": {"tools": {}},
                    "instructions": INSTRUCTIONS,
                    "_meta": {"io.modelcontextprotocol/serverInfo": server_info()},
                })
            }
            "initialize" if !modern => {
                let asked = params.get("protocolVersion").and_then(Value::as_str);
                let version = asked
                    .and_then(|a| LEGACY.into_iter().find(|v| *v == a))
                    .unwrap_or(LEGACY[0]);
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": server_info(),
                    "instructions": INSTRUCTIONS,
                })
            }
            "ping" => json!({}),
            "tools/list" => json!({"tools": tools::list(self.permissions())}),
            "tools/call" => self.call(params)?,
            _ => {
                return Err(Failure::new(
                    METHOD_NOT_FOUND,
                    format!("unknown method '{method}'"),
                ));
            }
        };
        if modern || method == "server/discover" {
            result["resultType"] = "complete".into();
            if method != "tools/call" {
                // The list follows the permissions, which change at any time.
                result["ttlMs"] = 0.into();
                result["cacheScope"] = "private".into();
            }
        }
        Ok(result)
    }

    fn call(&self, params: &Value) -> Result<Value, Failure> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| Failure::new(INVALID_PARAMS, "the tool name is missing"))?;
        let tool = tools::find(name)
            .ok_or_else(|| Failure::new(INVALID_PARAMS, format!("unknown tool '{name}'")))?;
        let arguments = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(v) if v.is_object() => v.clone(),
            Some(_) => {
                return Err(Failure::new(INVALID_PARAMS, "arguments must be an object"));
            }
        };
        let outcome = if self.permissions().allows(tool.access) {
            tools::run(tool.name, arguments, &mut self.0.workspace.lock())
        } else {
            Err(format!(
                "'{name}' is blocked: the user has to allow it in CutBeam, under Settings > MCP server"
            ))
        };
        Ok(match outcome {
            Ok(value) => json!({
                "content": [{"type": "text", "text": value.to_string()}],
                "structuredContent": value,
                "isError": false,
            }),
            Err(problem) => json!({
                "content": [{"type": "text", "text": problem}],
                "isError": true,
            }),
        })
    }
}

fn server_info() -> Value {
    json!({"name": "cutbeam", "title": "CutBeam", "version": env!("CARGO_PKG_VERSION")})
}
