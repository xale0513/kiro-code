use std::path::PathBuf;
use std::time::Instant;

use serde_json::json;
use tokio::sync::mpsc;

use crate::acp::client::AcpClient;
use crate::acp::mapper::{
    extract_session_new_commands, parse_initialize_result, parse_prompt_result,
    parse_session_new_result,
};
use crate::acp::transport::SpawnOptions;
use crate::acp::{JsonRpcId, SavedSessionSummary, SessionEvent};
use crate::config::EnginePreference;

#[derive(Debug)]
pub enum ActorCmd {
    Prompt(String),
    ExecuteSlash(String),
    CancelTurn,
    AnswerPermission {
        rpc_id: JsonRpcId,
        option_id: Option<String>,
    },
    SetMode(String),
    SetConfigOption {
        config_id: String,
        value: String,
    },
    NewSession,
    ForkSession,
    LoadSession(String),
    DeleteSession(String),
    RenameSession {
        session_id: String,
        title: String,
    },
    RecapSession,
    CallExtension {
        label: String,
        method: String,
        params: serde_json::Value,
    },
    ListSessions,
    CompactContext,
    Shutdown,
}

#[derive(Debug, Clone)]
pub struct RoutedSessionEvent {
    pub chat_id: u64,
    pub worktree: PathBuf,
    pub event: SessionEvent,
}

pub fn spawn_session_actor(
    chat_id: u64,
    worktree: PathBuf,
    spawn_opts: SpawnOptions,
    app_event_tx: mpsc::UnboundedSender<RoutedSessionEvent>,
) -> mpsc::UnboundedSender<ActorCmd> {
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<ActorCmd>();

    tokio::spawn(async move {
        let (acp_ev_tx, mut acp_ev_rx) = mpsc::unbounded_channel::<SessionEvent>();
        let wt_for_forward = worktree.clone();
        let app_tx_for_forward = app_event_tx.clone();

        tokio::spawn(async move {
            while let Some(ev) = acp_ev_rx.recv().await {
                if app_tx_for_forward
                    .send(RoutedSessionEvent {
                        chat_id,
                        worktree: wt_for_forward.clone(),
                        event: ev,
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        let client = match AcpClient::spawn(&worktree, &spawn_opts, acp_ev_tx.clone()) {
            Ok(c) => c,
            Err(err) => {
                let _ = app_event_tx.send(RoutedSessionEvent {
                    chat_id,
                    worktree,
                    event: SessionEvent::Error(format!("Failed to start kiro-cli acp: {err:#}")),
                });
                return;
            }
        };

        // 1. ACP initialize
        let init_res = client
            .request(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientInfo": {
                        "name": "kiro-code",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "clientCapabilities": {}
                }),
            )
            .await;

        match init_res {
            Ok(val) => {
                let _ = acp_ev_tx.send(parse_initialize_result(spawn_opts.engine, &val));
            }
            Err(err) => {
                let _ = acp_ev_tx.send(SessionEvent::Error(format!(
                    "ACP initialize failed: {err:#}"
                )));
                client.shutdown().await;
                return;
            }
        }

        // 2. ACP session/new
        let cwd_str = worktree.to_string_lossy().to_string();
        let new_res = client
            .request(
                "session/new",
                json!({
                    "cwd": cwd_str,
                    "mcpServers": [],
                }),
            )
            .await;

        let mut session_id: String = match new_res {
            Ok(val) => {
                if let Some(ev) = parse_session_new_result(&val) {
                    let sid = match &ev {
                        SessionEvent::SessionCreated { session_id, .. } => session_id.clone(),
                        _ => String::new(),
                    };
                    let _ = acp_ev_tx.send(ev);
                    let init_cmds = extract_session_new_commands(&val);
                    if !init_cmds.is_empty() {
                        let _ = acp_ev_tx.send(SessionEvent::AvailableCommandsUpdated(init_cmds));
                    }
                    sid
                } else {
                    let _ = acp_ev_tx.send(SessionEvent::Error(
                        "session/new did not return a sessionId".to_string(),
                    ));
                    client.shutdown().await;
                    return;
                }
            }
            Err(err) => {
                let _ = acp_ev_tx.send(SessionEvent::Error(format!(
                    "ACP session/new failed: {err:#}"
                )));
                client.shutdown().await;
                return;
            }
        };

        // If v3 and an initial agent override was requested, switch mode immediately via ACP.
        if spawn_opts.engine == EnginePreference::V3
            && let Some(initial_agent) = &spawn_opts.v2_agent
            && !initial_agent.is_empty()
        {
            let _ = client
                .request(
                    "session/set_mode",
                    json!({
                        "sessionId": session_id,
                        "modeId": initial_agent,
                    }),
                )
                .await;
            let _ = acp_ev_tx.send(SessionEvent::CurrentModeChanged(initial_agent.clone()));
        }

        // If v3 and trust_all_tools was explicitly configured, ensure autopilot=on; otherwise leave server default.
        if spawn_opts.engine == EnginePreference::V3 && spawn_opts.v2_trust_all {
            let _ = client
                .request(
                    "session/set_config_option",
                    json!({
                        "sessionId": session_id,
                        "configId": "autopilot",
                        "value": "on",
                    }),
                )
                .await;
        }

        // 3. Command processing loop (non-blocking during active prompts!)
        while let Some(cmd) = cmd_rx.recv().await {
            match cmd {
                ActorCmd::ExecuteSlash(raw_cmd) => {
                    let c = client.clone();
                    let ev_tx = acp_ev_tx.clone();
                    let sid = session_id.clone();
                    let engine = spawn_opts.engine;
                    tokio::spawn(async move {
                        if engine == EnginePreference::V2 {
                            // Try native v2 `_kiro.dev/commands/execute`, falling back to `session/prompt`
                            let exec_res = c
                                .request(
                                    "_kiro.dev/commands/execute",
                                    json!({
                                        "sessionId": sid,
                                        "command": raw_cmd,
                                    }),
                                )
                                .await;
                            if let Ok(val) = exec_res {
                                if let Some(msg) = val
                                    .get("output")
                                    .or_else(|| val.get("message"))
                                    .and_then(|v| v.as_str())
                                    && !msg.is_empty()
                                {
                                    let _ = ev_tx.send(SessionEvent::TextDelta(msg.to_string()));
                                }
                                let _ = ev_tx.send(SessionEvent::TurnFinished {
                                    stop_reason: "end_turn".to_string(),
                                    duration_ms: 0,
                                    credits_delta: None,
                                    credits_total: None,
                                });
                                return;
                            }
                        }
                        let started = Instant::now();
                        let res = c
                            .request(
                                "session/prompt",
                                json!({
                                    "sessionId": sid,
                                    "prompt": [{ "type": "text", "text": raw_cmd }]
                                }),
                            )
                            .await;
                        let elapsed = started.elapsed().as_millis() as u64;
                        match res {
                            Ok(val) => {
                                let _ = ev_tx.send(parse_prompt_result(&val, elapsed));
                            }
                            Err(err) => {
                                let _ = ev_tx
                                    .send(SessionEvent::Error(format!("Command failed: {err:#}")));
                            }
                        }
                    });
                }
                ActorCmd::NewSession => {
                    let cwd = worktree.to_string_lossy().to_string();
                    match client
                        .request(
                            "session/new",
                            json!({
                                "cwd": cwd,
                                "mcpServers": [],
                            }),
                        )
                        .await
                    {
                        Ok(val) => {
                            if let Some(ev) = parse_session_new_result(&val) {
                                if let SessionEvent::SessionCreated {
                                    session_id: ref new_sid,
                                    ..
                                } = ev
                                {
                                    session_id = new_sid.clone();
                                }
                                let _ = acp_ev_tx.send(ev);
                            }
                        }
                        Err(err) => {
                            let _ = acp_ev_tx.send(SessionEvent::Error(format!(
                                "session/new failed: {err:#}"
                            )));
                        }
                    }
                }
                ActorCmd::ForkSession => {
                    let cwd = worktree.to_string_lossy().to_string();
                    match client
                        .request(
                            "session/fork",
                            json!({
                                "sessionId": session_id,
                                "cwd": cwd,
                            }),
                        )
                        .await
                    {
                        Ok(val) => {
                            if let Some(new_sid) = val.get("sessionId").and_then(|v| v.as_str()) {
                                session_id = new_sid.to_string();
                            }
                            if let Some(ev) = parse_session_new_result(&val) {
                                let _ = acp_ev_tx.send(ev);
                            }
                        }
                        Err(err) => {
                            let _ = acp_ev_tx.send(SessionEvent::Error(format!(
                                "session/fork failed: {err:#}"
                            )));
                        }
                    }
                }
                ActorCmd::DeleteSession(target_sid) => {
                    let c = client.clone();
                    let ev_tx = acp_ev_tx.clone();
                    let cwd = worktree.to_string_lossy().to_string();
                    tokio::spawn(async move {
                        let res = c
                            .request(
                                "_kiro/session/delete",
                                json!({ "sessionId": target_sid }),
                            )
                            .await;
                        if res.is_err() {
                            let _ = c
                                .request(
                                    "session/delete",
                                    json!({ "sessionId": target_sid }),
                                )
                                .await;
                        }
                        if let Ok(val) = c.request("session/list", json!({ "cwd": cwd })).await
                            && let Some(arr) = val.get("sessions").and_then(|v| v.as_array())
                        {
                            let parsed = arr
                                .iter()
                                .filter_map(|s| {
                                    Some(SavedSessionSummary {
                                        session_id: s.get("sessionId")?.as_str()?.to_string(),
                                        title: s
                                            .get("title")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("Saved session")
                                            .to_string(),
                                        updated_at: s
                                            .get("updatedAt")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_string(),
                                        cwd: s
                                            .get("cwd")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_string(),
                                    })
                                })
                                .collect();
                            let _ = ev_tx.send(SessionEvent::SessionsListUpdated(parsed));
                        }
                    });
                }
                ActorCmd::RenameSession { session_id: sid, title } => {
                    let c = client.clone();
                    tokio::spawn(async move {
                        let _ = c
                            .request(
                                "_kiro/session/rename",
                                json!({
                                    "sessionId": sid,
                                    "title": title,
                                }),
                            )
                            .await;
                    });
                }
                ActorCmd::RecapSession => {
                    let c = client.clone();
                    let ev_tx = acp_ev_tx.clone();
                    let sid = session_id.clone();
                    tokio::spawn(async move {
                        match c
                            .request("_kiro/session/recap", json!({ "sessionId": sid }))
                            .await
                        {
                            Ok(val) => {
                                let text = val
                                    .get("recap")
                                    .or_else(|| val.get("summary"))
                                    .and_then(|v| v.as_str())
                                    .map(str::to_string)
                                    .unwrap_or_else(|| {
                                        serde_json::to_string_pretty(&val).unwrap_or_default()
                                    });
                                let _ = ev_tx.send(SessionEvent::TextDelta(format!(
                                    "**Session Recap:**\n{text}"
                                )));
                                let _ = ev_tx.send(SessionEvent::TurnFinished {
                                    stop_reason: "end_turn".to_string(),
                                    duration_ms: 0,
                                    credits_delta: None,
                                    credits_total: None,
                                });
                            }
                            Err(err) => {
                                let _ = ev_tx.send(SessionEvent::Error(format!(
                                    "Recap failed: {err:#}"
                                )));
                            }
                        }
                    });
                }
                ActorCmd::CallExtension {
                    label,
                    method,
                    mut params,
                } => {
                    let c = client.clone();
                    let ev_tx = acp_ev_tx.clone();
                    let sid = session_id.clone();
                    if let Some(obj) = params.as_object_mut()
                        && !obj.contains_key("sessionId")
                    {
                        obj.insert("sessionId".to_string(), json!(sid));
                    }
                    tokio::spawn(async move {
                        match c.request(&method, params).await {
                            Ok(val) => {
                                let pretty =
                                    serde_json::to_string_pretty(&val).unwrap_or_default();
                                let _ = ev_tx.send(SessionEvent::TextDelta(format!(
                                    "**{label}:**\n```json\n{pretty}\n```"
                                )));
                                let _ = ev_tx.send(SessionEvent::TurnFinished {
                                    stop_reason: "end_turn".to_string(),
                                    duration_ms: 0,
                                    credits_delta: None,
                                    credits_total: None,
                                });
                            }
                            Err(err) => {
                                let _ = ev_tx.send(SessionEvent::Error(format!(
                                    "{label} ({method}) failed: {err:#}"
                                )));
                            }
                        }
                    });
                }
                ActorCmd::Prompt(text) => {
                    let c = client.clone();
                    let ev_tx = acp_ev_tx.clone();
                    let sid = session_id.clone();
                    tokio::spawn(async move {
                        let started = Instant::now();
                        let res = c
                            .request(
                                "session/prompt",
                                json!({
                                    "sessionId": sid,
                                    "prompt": [
                                        {
                                            "type": "text",
                                            "text": text,
                                        }
                                    ]
                                }),
                            )
                            .await;
                        let elapsed = started.elapsed().as_millis() as u64;
                        match res {
                            Ok(val) => {
                                let _ = ev_tx.send(parse_prompt_result(&val, elapsed));
                            }
                            Err(err) => {
                                let _ = ev_tx.send(SessionEvent::Error(format!(
                                    "Prompt failed: {err:#}"
                                )));
                            }
                        }
                    });
                }
                ActorCmd::CancelTurn => {
                    let _ = client
                        .notify(
                            "session/cancel",
                            json!({
                                "sessionId": session_id,
                            }),
                        )
                        .await;
                }
                ActorCmd::AnswerPermission { rpc_id, option_id } => {
                    let result = match option_id {
                        Some(opt) => json!({
                            "outcome": {
                                "outcome": "selected",
                                "optionId": opt,
                            }
                        }),
                        None => json!({
                            "outcome": {
                                "outcome": "cancelled",
                            }
                        }),
                    };
                    let _ = client.respond(rpc_id, result).await;
                }
                ActorCmd::SetMode(mode_id) => {
                    let c = client.clone();
                    let ev_tx = acp_ev_tx.clone();
                    let sid = session_id.clone();
                    tokio::spawn(async move {
                        let res = c
                            .request(
                                "session/set_mode",
                                json!({
                                    "sessionId": sid,
                                    "modeId": mode_id,
                                }),
                            )
                            .await;
                        match res {
                            Ok(_) => {
                                let _ = ev_tx.send(SessionEvent::CurrentModeChanged(mode_id));
                            }
                            Err(err) => {
                                let _ = ev_tx.send(SessionEvent::Error(format!(
                                    "Failed to switch agent/mode: {err:#}"
                                )));
                            }
                        }
                    });
                }
                ActorCmd::SetConfigOption { config_id, value } => {
                    let c = client.clone();
                    let ev_tx = acp_ev_tx.clone();
                    let sid = session_id.clone();
                    tokio::spawn(async move {
                        let res = c
                            .request(
                                "session/set_config_option",
                                json!({
                                    "sessionId": sid,
                                    "configId": config_id,
                                    "value": value,
                                }),
                            )
                            .await;
                        match res {
                            Ok(val) => {
                                if let Some(ev) = parse_session_new_result(&json!({
                                    "sessionId": sid,
                                    "configOptions": val.get("configOptions").cloned().unwrap_or_default()
                                })) {
                                    let _ = ev_tx.send(ev);
                                }
                            }
                            Err(err) => {
                                let _ = ev_tx.send(SessionEvent::Error(format!(
                                    "Failed to set `{config_id}`: {err:#}"
                                )));
                            }
                        }
                    });
                }
                ActorCmd::LoadSession(target_sid) => {
                    let cwd = worktree.to_string_lossy().to_string();
                    match client
                        .request(
                            "session/load",
                            json!({
                                "sessionId": target_sid,
                                "cwd": cwd,
                                "mcpServers": [],
                            }),
                        )
                        .await
                    {
                        Ok(val) => {
                            session_id = target_sid.clone();
                            let mut merged = val;
                            if merged.get("sessionId").is_none()
                                && let Some(obj) = merged.as_object_mut()
                            {
                                obj.insert("sessionId".to_string(), json!(target_sid));
                            }
                            if let Some(ev) = parse_session_new_result(&merged) {
                                let _ = acp_ev_tx.send(ev);
                            }
                        }
                        Err(err) => {
                            let _ = acp_ev_tx.send(SessionEvent::Error(format!(
                                "Failed to resume session: {err:#}"
                            )));
                        }
                    }
                }
                ActorCmd::ListSessions => {
                    let cwd = worktree.to_string_lossy().to_string();
                    let c = client.clone();
                    let ev_tx = acp_ev_tx.clone();
                    tokio::spawn(async move {
                        if let Ok(val) = c
                            .request(
                                "session/list",
                                json!({
                                    "cwd": cwd,
                                }),
                            )
                            .await
                            && let Some(arr) = val.get("sessions").and_then(|v| v.as_array())
                        {
                            let parsed = arr
                                .iter()
                                .filter_map(|s| {
                                    Some(SavedSessionSummary {
                                        session_id: s.get("sessionId")?.as_str()?.to_string(),
                                        title: s
                                            .get("title")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("Saved session")
                                            .to_string(),
                                        updated_at: s
                                            .get("updatedAt")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_string(),
                                        cwd: s
                                            .get("cwd")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("")
                                            .to_string(),
                                    })
                                })
                                .collect();
                            let _ = ev_tx.send(SessionEvent::SessionsListUpdated(parsed));
                        }
                    });
                }
                ActorCmd::CompactContext => {
                    let c = client.clone();
                    let sid = session_id.clone();
                    tokio::spawn(async move {
                        let _ = c
                            .request(
                                "_kiro/session/compact",
                                json!({
                                    "sessionId": sid,
                                }),
                            )
                            .await;
                    });
                }
                ActorCmd::Shutdown => {
                    client.shutdown().await;
                    break;
                }
            }
        }
    });

    cmd_tx
}
