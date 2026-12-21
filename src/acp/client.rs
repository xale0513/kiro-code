use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use tokio::sync::{Mutex, mpsc, oneshot};

use crate::acp::mapper::{map_notification, parse_permission_request, truncate_chars};
use crate::acp::transport::{AcpProcess, SpawnOptions, WireInbound};
use crate::acp::{FrameDirection, JsonRpcId, SessionEvent};

#[derive(Clone)]
pub struct AcpClient {
    inner: Arc<AcpClientInner>,
}

struct AcpClientInner {
    proc: Mutex<AcpProcess>,
    next_id: AtomicI64,
    pending: Mutex<HashMap<i64, oneshot::Sender<Result<Value>>>>,
    event_tx: mpsc::UnboundedSender<SessionEvent>,
}

impl AcpClient {
    pub fn spawn(
        cwd: &Path,
        opts: &SpawnOptions,
        event_tx: mpsc::UnboundedSender<SessionEvent>,
    ) -> Result<Self> {
        let (proc, mut wire_rx) = AcpProcess::spawn(cwd, opts)?;
        let inner = Arc::new(AcpClientInner {
            proc: Mutex::new(proc),
            next_id: AtomicI64::new(1),
            pending: Mutex::new(HashMap::new()),
            event_tx,
        });

        let loop_inner = Arc::clone(&inner);
        let cwd_buf = cwd.to_path_buf();
        tokio::spawn(async move {
            while let Some(item) = wire_rx.recv().await {
                match item {
                    WireInbound::StdoutLine(line) => {
                        let _ = loop_inner.event_tx.send(SessionEvent::RawLog {
                            direction: FrameDirection::Recv,
                            line: truncate_chars(&line, 1200),
                        });
                        if let Ok(frame) = serde_json::from_str::<Value>(&line) {
                            handle_incoming_frame(&loop_inner, &cwd_buf, frame).await;
                        }
                    }
                    WireInbound::StderrLine(line) => {
                        if !line.trim().is_empty() {
                            let _ = loop_inner.event_tx.send(SessionEvent::RawLog {
                                direction: FrameDirection::Stderr,
                                line: truncate_chars(&line, 800),
                            });
                        }
                    }
                }
            }
            let code = loop_inner.proc.lock().await.try_wait().await.flatten();
            // Fail any outstanding requests cleanly so callers never hang.
            let mut pending = loop_inner.pending.lock().await;
            for (_, tx) in pending.drain() {
                let _ = tx.send(Err(anyhow!("kiro-cli acp process exited")));
            }
            let _ = loop_inner
                .event_tx
                .send(SessionEvent::ProcessExited { code });
        });

        Ok(Self { inner })
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&payload)?;
        let (tx, rx) = oneshot::channel();
        self.inner.pending.lock().await.insert(id, tx);

        let _ = self.inner.event_tx.send(SessionEvent::RawLog {
            direction: FrameDirection::Send,
            line: truncate_chars(&line, 1200),
        });

        if let Err(err) = self.inner.proc.lock().await.send_line(line) {
            self.inner.pending.lock().await.remove(&id);
            return Err(err);
        }

        rx.await.context("ACP response channel dropped")?
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&payload)?;
        let _ = self.inner.event_tx.send(SessionEvent::RawLog {
            direction: FrameDirection::Send,
            line: truncate_chars(&line, 1200),
        });
        self.inner.proc.lock().await.send_line(line)
    }

    pub async fn respond(&self, id: JsonRpcId, result: Value) -> Result<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        });
        let line = serde_json::to_string(&payload)?;
        let _ = self.inner.event_tx.send(SessionEvent::RawLog {
            direction: FrameDirection::Send,
            line: truncate_chars(&line, 1200),
        });
        self.inner.proc.lock().await.send_line(line)
    }

    pub async fn shutdown(&self) {
        self.inner.proc.lock().await.shutdown().await;
    }
}

async fn handle_incoming_frame(inner: &AcpClientInner, cwd: &Path, frame: Value) {
    let has_method = frame.get("method").and_then(Value::as_str).is_some();
    let has_id = frame.get("id").is_some() && !frame["id"].is_null();

    match (has_method, has_id) {
        // Incoming request from agent -> client!
        (true, true) => {
            let method = frame["method"].as_str().unwrap_or("");
            let rpc_id: JsonRpcId = match serde_json::from_value(frame["id"].clone()) {
                Ok(v) => v,
                Err(_) => return,
            };
            let params = frame.get("params").cloned().unwrap_or(Value::Null);
            match method {
                "_kiro/terminal/shell_type" => {
                    let shell = detect_shell_type();
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": rpc_id,
                        "result": { "shellType": shell },
                    });
                    send_raw_reply(inner, resp).await;
                }
                "session/request_permission" => {
                    let ev = parse_permission_request(rpc_id, &params);
                    let _ = inner.event_tx.send(ev);
                }
                "fs/read_text_file" => {
                    let resp = handle_fs_read(&rpc_id, cwd, &params);
                    send_raw_reply(inner, resp).await;
                }
                "fs/write_text_file" => {
                    let resp = handle_fs_write(&rpc_id, cwd, &params);
                    send_raw_reply(inner, resp).await;
                }
                _ => {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": rpc_id,
                        "error": {
                            "code": -32601,
                            "message": format!("Method not supported by kiro-code: {method}"),
                        }
                    });
                    send_raw_reply(inner, resp).await;
                }
            }
        }
        // Notification from agent -> client
        (true, false) => {
            let method = frame["method"].as_str().unwrap_or("");
            let params = frame.get("params").cloned().unwrap_or(Value::Null);
            for ev in map_notification(method, &params) {
                let _ = inner.event_tx.send(ev);
            }
        }
        // Response to client -> agent request
        (false, true) => {
            if let Some(id_num) = frame["id"].as_i64()
                && let Some(tx) = inner.pending.lock().await.remove(&id_num)
            {
                if let Some(err_obj) = frame.get("error") {
                    let msg = err_obj
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("ACP error");
                    let code = err_obj.get("code").and_then(Value::as_i64).unwrap_or(-1);
                    let _ = tx.send(Err(anyhow!("ACP error ({code}): {msg}")));
                } else {
                    let result = frame.get("result").cloned().unwrap_or(Value::Null);
                    let _ = tx.send(Ok(result));
                }
            }
        }
        (false, false) => {}
    }
}

async fn send_raw_reply(inner: &AcpClientInner, payload: Value) {
    if let Ok(line) = serde_json::to_string(&payload) {
        let _ = inner.event_tx.send(SessionEvent::RawLog {
            direction: FrameDirection::Send,
            line: truncate_chars(&line, 1200),
        });
        let _ = inner.proc.lock().await.send_line(line);
    }
}

fn detect_shell_type() -> String {
    std::env::var("SHELL")
        .ok()
        .and_then(|s| {
            Path::new(&s)
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string)
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "zsh".to_string())
}

fn handle_fs_read(rpc_id: &JsonRpcId, cwd: &Path, params: &Value) -> Value {
    let Some(path_str) = params.get("path").and_then(Value::as_str) else {
        return json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "error": {"code": -32602, "message": "missing path"}
        });
    };
    let target = if Path::new(path_str).is_absolute() {
        Path::new(path_str).to_path_buf()
    } else {
        cwd.join(path_str)
    };
    match std::fs::read_to_string(&target) {
        Ok(content) => json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "result": { "content": content }
        }),
        Err(err) => json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "error": { "code": -32000, "message": err.to_string() }
        }),
    }
}

fn handle_fs_write(rpc_id: &JsonRpcId, cwd: &Path, params: &Value) -> Value {
    let Some(path_str) = params.get("path").and_then(Value::as_str) else {
        return json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "error": {"code": -32602, "message": "missing path"}
        });
    };
    let content = params.get("content").and_then(Value::as_str).unwrap_or("");
    let target = if Path::new(path_str).is_absolute() {
        Path::new(path_str).to_path_buf()
    } else {
        cwd.join(path_str)
    };
    if let Some(parent) = target.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::write(&target, content) {
        Ok(()) => json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "result": {}
        }),
        Err(err) => json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "error": { "code": -32000, "message": err.to_string() }
        }),
    }
}
