use serde_json::Value;

use crate::acp::{
    AcpConfigOption, AcpModeInfo, AcpSelectChoice, ContextBreakdown, FileDiff, JsonRpcId,
    McpRuntimeStatus, McpToolInfo, PermissionOptionInfo, PlanStep, PowerItem, RemoteSlashCommand,
    SavedSessionSummary, SessionEvent, SkillRuntimeItem, SteeringRuntimeDoc, ToolStatus,
    ToolTagInfo,
};
use crate::config::EnginePreference;

pub fn parse_initialize_result(engine: EnginePreference, result: &Value) -> SessionEvent {
    let log_dir = result
        .pointer("/agentCapabilities/_meta/kiro/logging/logDir")
        .and_then(Value::as_str)
        .map(str::to_string);
    SessionEvent::Initialized { engine, log_dir }
}

pub fn parse_session_new_result(result: &Value) -> Option<SessionEvent> {
    let session_id = result.get("sessionId")?.as_str()?.to_string();
    let current_mode = result
        .pointer("/modes/currentModeId")
        .and_then(Value::as_str)
        .or_else(|| result.pointer("/_meta/agentMode").and_then(Value::as_str))
        .map(str::to_string);

    let mut modes = Vec::new();
    if let Some(arr) = result
        .pointer("/modes/availableModes")
        .and_then(Value::as_array)
    {
        for m in arr {
            if let Some(id) = m.get("id").and_then(Value::as_str) {
                let name = m
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_string();
                let description = m
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let source = m
                    .pointer("/_meta/kiro/source")
                    .and_then(Value::as_str)
                    .or_else(|| {
                        m.pointer("/_meta/kiro/resource/source/origin")
                            .and_then(Value::as_str)
                    })
                    .unwrap_or("local")
                    .to_string();
                modes.push(AcpModeInfo {
                    id: id.to_string(),
                    name,
                    description,
                    source,
                });
            }
        }
    }

    let config_options = result
        .get("configOptions")
        .and_then(Value::as_array)
        .map(|arr| parse_config_options(arr))
        .unwrap_or_default();

    Some(SessionEvent::SessionCreated {
        session_id,
        current_mode,
        modes,
        config_options,
    })
}

pub fn extract_session_new_commands(result: &Value) -> Vec<RemoteSlashCommand> {
    result
        .get("availableCommands")
        .or_else(|| result.pointer("/_meta/kiro/availableCommands"))
        .or_else(|| result.pointer("/_meta/kiro/commands"))
        .and_then(Value::as_array)
        .map(|arr| parse_remote_commands(arr))
        .unwrap_or_default()
}

fn parse_remote_commands(arr: &[Value]) -> Vec<RemoteSlashCommand> {
    arr.iter()
        .filter_map(|c| {
            let raw_name = c
                .get("name")
                .or_else(|| c.get("command"))
                .and_then(Value::as_str)?
                .trim();
            if raw_name.is_empty() {
                return None;
            }
            let slash_name = if raw_name.starts_with('/') {
                raw_name.to_string()
            } else {
                format!("/{raw_name}")
            };
            let description = c
                .get("description")
                .or_else(|| c.get("title"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let input_hint = c
                .pointer("/input/hint")
                .or_else(|| c.get("inputHint"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Some(RemoteSlashCommand {
                name: slash_name,
                description,
                input_hint,
            })
        })
        .collect()
}

pub fn parse_prompt_result(result: &Value, duration_ms: u64) -> SessionEvent {
    let stop_reason = result
        .get("stopReason")
        .and_then(Value::as_str)
        .unwrap_or("end_turn")
        .to_string();
    let (credits_delta, credits_total) = extract_credits(result);
    SessionEvent::TurnFinished {
        stop_reason,
        duration_ms,
        credits_delta,
        credits_total,
    }
}

pub fn parse_permission_request(rpc_id: JsonRpcId, params: &Value) -> SessionEvent {
    let tool_call = params.get("toolCall").unwrap_or(params);
    let tool_call_id = tool_call
        .get("toolCallId")
        .or_else(|| tool_call.get("id"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let title = tool_call
        .get("title")
        .or_else(|| params.get("title"))
        .and_then(Value::as_str)
        .unwrap_or("Tool execution requires permission")
        .to_string();

    let mut detail_parts = Vec::new();
    if let Some(raw_input) = tool_call.get("rawInput") {
        let preview = summarize_json_value(raw_input, 280);
        if !preview.is_empty() {
            detail_parts.push(preview);
        }
    }
    if let Some(content) = tool_call.get("content")
        && let Some(text) = extract_text_from_content(content)
        && !text.trim().is_empty()
    {
        detail_parts.push(truncate_chars(text.trim(), 280));
    }
    if let Some(locs) = tool_call.get("locations").and_then(Value::as_array) {
        let paths: Vec<String> = locs
            .iter()
            .filter_map(|l| l.get("path").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        if !paths.is_empty() {
            detail_parts.push(format!("files: {}", paths.join(", ")));
        }
    }
    let detail = detail_parts.join("\n");

    let mut options = Vec::new();
    if let Some(arr) = params.get("options").and_then(Value::as_array) {
        for opt in arr {
            if let Some(option_id) = opt
                .get("optionId")
                .or_else(|| opt.get("id"))
                .and_then(Value::as_str)
            {
                let name = opt
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(option_id)
                    .to_string();
                let kind = opt
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or(option_id)
                    .to_string();
                options.push(PermissionOptionInfo {
                    option_id: option_id.to_string(),
                    name,
                    kind,
                });
            }
        }
    }
    if options.is_empty() {
        options.push(PermissionOptionInfo {
            option_id: "allow_once".to_string(),
            name: "Approve once".to_string(),
            kind: "allow_once".to_string(),
        });
        options.push(PermissionOptionInfo {
            option_id: "allow_always".to_string(),
            name: "Always allow".to_string(),
            kind: "allow_always".to_string(),
        });
        options.push(PermissionOptionInfo {
            option_id: "reject_once".to_string(),
            name: "Deny".to_string(),
            kind: "reject_once".to_string(),
        });
    }

    SessionEvent::PermissionRequested {
        rpc_id,
        tool_call_id,
        title,
        detail,
        options,
    }
}

pub fn map_notification(method: &str, params: &Value) -> Vec<SessionEvent> {
    let mut out = Vec::new();
    match method {
        "session/update" => {
            let update = params.get("update").unwrap_or(params);
            map_session_update(update, &mut out);
        }
        "_kiro.dev/metadata" | "_kiro/metadata" => {
            let context_pct = params
                .get("contextUsagePercentage")
                .and_then(Value::as_f64)
                .map(|v| v as f32);
            let (credits_delta, credits_total) = extract_credits(params);
            out.push(SessionEvent::MetadataUpdated {
                credits_delta,
                credits_total,
                context_pct,
                breakdown: None,
            });
        }
        "_kiro/mcp/status" => {
            if let Some(servers) = params.get("servers").and_then(Value::as_array) {
                let mut list = Vec::with_capacity(servers.len());
                for srv in servers {
                    let Some(name) = srv.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    let status = srv
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_string();
                    let layer = srv
                        .pointer("/_meta/kiro/resource/layer")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let scope = if layer.contains("workspace") {
                        "local"
                    } else if layer.contains("user") {
                        "global"
                    } else {
                        "runtime"
                    }
                    .to_string();
                    let error = srv
                        .get("error")
                        .or_else(|| srv.get("message"))
                        .and_then(|v| {
                            v.as_str()
                                .map(str::to_string)
                                .or_else(|| v.get("message").and_then(Value::as_str).map(str::to_string))
                        });
                    let mut tools = Vec::new();
                    if let Some(t_arr) = srv.get("tools").and_then(Value::as_array) {
                        for t in t_arr {
                            if let Some(t_name) = t.get("name").and_then(Value::as_str) {
                                let params = t
                                    .pointer("/inputSchema/properties")
                                    .and_then(Value::as_object)
                                    .map(|m| m.keys().cloned().collect())
                                    .unwrap_or_default();
                                tools.push(McpToolInfo {
                                    name: t_name.to_string(),
                                    description: t
                                        .get("description")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .lines()
                                        .find(|l| !l.trim().is_empty())
                                        .unwrap_or("")
                                        .trim()
                                        .to_string(),
                                    disabled: t
                                        .get("disabled")
                                        .and_then(Value::as_bool)
                                        .unwrap_or(false),
                                    params,
                                });
                            }
                        }
                    }
                    list.push(McpRuntimeStatus {
                        name: name.to_string(),
                        status,
                        scope,
                        tools,
                        error,
                    });
                }
                out.push(SessionEvent::McpStatusSnapshot(list));
            }
        }
        "_kiro.dev/mcp/server_initialized" => {
            if let Some(name) = params.get("serverName").and_then(Value::as_str) {
                out.push(SessionEvent::McpSingleServerUpdate {
                    name: name.to_string(),
                    status: "connected".to_string(),
                    error: None,
                });
            }
        }
        "_kiro.dev/mcp/server_initializing" => {
            if let Some(name) = params.get("serverName").and_then(Value::as_str) {
                out.push(SessionEvent::McpSingleServerUpdate {
                    name: name.to_string(),
                    status: "connecting".to_string(),
                    error: None,
                });
            }
        }
        "_kiro.dev/mcp/server_init_failure" => {
            if let Some(name) = params.get("serverName").and_then(Value::as_str) {
                let error = params
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                out.push(SessionEvent::McpSingleServerUpdate {
                    name: name.to_string(),
                    status: "failed".to_string(),
                    error,
                });
            }
        }
        "_kiro/tools/didChange" => {
            if let Some(tags) = params.get("tags").and_then(Value::as_array) {
                let parsed = tags
                    .iter()
                    .filter_map(|t| {
                        let tag = t.get("tag")?.as_str()?.to_string();
                        let source = t
                            .get("source")
                            .and_then(Value::as_str)
                            .unwrap_or("builtin")
                            .to_string();
                        let description = t
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .lines()
                            .next()
                            .unwrap_or("")
                            .to_string();
                        Some(ToolTagInfo {
                            source,
                            tag,
                            description,
                        })
                    })
                    .collect();
                out.push(SessionEvent::ToolsChanged(parsed));
            }
        }
        "_kiro/steering/documents_changed" => {
            if let Some(docs) = params.get("documents").and_then(Value::as_array) {
                let parsed = docs
                    .iter()
                    .filter_map(|d| {
                        Some(SteeringRuntimeDoc {
                            name: d.get("name")?.as_str()?.to_string(),
                            scope: d
                                .get("scope")
                                .and_then(Value::as_str)
                                .unwrap_or("local")
                                .to_string(),
                            uri: d
                                .get("uri")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            inclusion: d
                                .get("inclusion")
                                .and_then(Value::as_str)
                                .unwrap_or("always")
                                .to_string(),
                        })
                    })
                    .collect();
                out.push(SessionEvent::SteeringChanged(parsed));
            }
        }
        "_kiro/progressive_context/items_changed" => {
            if let Some(items) = params.get("items").and_then(Value::as_array) {
                let parsed = items
                    .iter()
                    .filter_map(|it| {
                        Some(SkillRuntimeItem {
                            name: it.get("name")?.as_str()?.to_string(),
                            description: it
                                .get("description")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            scope: it
                                .get("scope")
                                .and_then(Value::as_str)
                                .unwrap_or("global")
                                .to_string(),
                            uri: it
                                .get("uri")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            matched: false,
                            tokens: 0,
                        })
                    })
                    .collect();
                out.push(SessionEvent::SkillsChanged(parsed));
            }
        }
        "_kiro/powers/items_changed" => {
            if let Some(powers) = params.get("powers").and_then(Value::as_array) {
                let parsed = powers
                    .iter()
                    .filter_map(|p| {
                        Some(PowerItem {
                            name: p.get("name")?.as_str()?.to_string(),
                            description: p
                                .get("description")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                        })
                    })
                    .collect();
                out.push(SessionEvent::PowersChanged(parsed));
            }
        }
        "_kiro.dev/subagent/list_update" => {
            if let Some(subs) = params.get("subagents").and_then(Value::as_array) {
                let names = subs
                    .iter()
                    .filter_map(|s| {
                        s.get("name")
                            .or_else(|| s.get("id"))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .collect();
                out.push(SessionEvent::SubagentsChanged(names));
            }
        }
        "_kiro.dev/commands/available" | "_kiro/commands/available" => {
            if let Some(cmds) = params
                .get("commands")
                .or_else(|| params.get("availableCommands"))
                .and_then(Value::as_array)
            {
                let parsed = parse_remote_commands(cmds);
                if !parsed.is_empty() {
                    out.push(SessionEvent::AvailableCommandsUpdated(parsed));
                }
            }
        }
        "_kiro/customAgent/config_error" => {
            let path = params.get("path").and_then(Value::as_str).unwrap_or("agent");
            let err = params
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("invalid config");
            out.push(SessionEvent::ConfigWarning(format!("{path}: {err}")));
        }
        "_kiro/sessions/changed" => {
            if let Some(upserted) = params.get("upserted").and_then(Value::as_array) {
                let list = upserted
                    .iter()
                    .filter_map(|s| {
                        Some(SavedSessionSummary {
                            session_id: s.get("sessionId")?.as_str()?.to_string(),
                            title: s
                                .get("title")
                                .and_then(Value::as_str)
                                .unwrap_or("Session")
                                .to_string(),
                            updated_at: s
                                .get("updatedAt")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            cwd: s
                                .get("cwd")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                        })
                    })
                    .collect();
                out.push(SessionEvent::SessionsListUpdated(list));
            }
        }
        _ => {}
    }
    out
}

fn map_session_update(update: &Value, out: &mut Vec<SessionEvent>) {
    let kind = update
        .get("sessionUpdate")
        .and_then(Value::as_str)
        .unwrap_or("");
    match kind {
        "agent_message_chunk" => {
            if let Some(content) = update.get("content") {
                let ctype = content.get("type").and_then(Value::as_str).unwrap_or("");
                let op_type = update
                    .pointer("/_meta/kiro/operationType")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if matches!(ctype, "thinking" | "thought" | "reasoning")
                    || op_type.eq_ignore_ascii_case("reasoning")
                {
                    if let Some(text) = extract_text_from_content(content)
                        && !text.is_empty()
                    {
                        out.push(SessionEvent::ThoughtDelta(text));
                    }
                } else if let Some(text) = extract_text_from_content(content)
                    && !text.is_empty()
                {
                    out.push(SessionEvent::TextDelta(text));
                }
            }
        }
        "agent_thought_chunk" | "thought_chunk" | "thinking_chunk" | "reasoning_chunk" => {
            if let Some(content) = update.get("content")
                && let Some(text) = extract_text_from_content(content)
                && !text.is_empty()
            {
                out.push(SessionEvent::ThoughtDelta(text));
            }
        }
        "user_message_chunk" => {
            if let Some(content) = update.get("content")
                && let Some(text) = extract_text_from_content(content)
                && !text.is_empty()
            {
                out.push(SessionEvent::UserReplayDelta(text));
            }
        }
        "tool_call" => {
            let id = update
                .get("toolCallId")
                .or_else(|| update.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_string();
            let title = update
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_string();
            let raw_name = update
                .pointer("/_meta/kiro/toolName")
                .or_else(|| update.get("name"))
                .and_then(Value::as_str)
                .unwrap_or(&title);
            let (mcp_server, name) = split_mcp_tool_name(raw_name, &title, update);
            let tool_kind = update
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("other")
                .to_string();
            let status = update
                .get("status")
                .and_then(Value::as_str)
                .map(ToolStatus::from_acp_str)
                .unwrap_or(ToolStatus::InProgress);
            let input_preview = update
                .get("rawInput")
                .map(|v| summarize_json_value(v, 240))
                .unwrap_or_default();
            let diff = update.get("content").and_then(extract_diff_from_content);
            out.push(SessionEvent::ToolCallStarted {
                id,
                title,
                name,
                mcp_server,
                kind: tool_kind,
                status,
                input_preview,
                diff,
            });
        }
        "tool_call_update" => {
            let id = update
                .get("toolCallId")
                .or_else(|| update.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_string();
            let title = update
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_string);
            let status = update
                .get("status")
                .and_then(Value::as_str)
                .map(ToolStatus::from_acp_str);
            let diff = update.get("content").and_then(extract_diff_from_content);
            let output_preview = update
                .get("content")
                .and_then(extract_text_from_content)
                .or_else(|| {
                    update
                        .get("rawOutput")
                        .map(|v| summarize_json_value(v, 360))
                })
                .filter(|s| !s.trim().is_empty())
                .map(|s| truncate_chars(s.trim(), 480));
            out.push(SessionEvent::ToolCallUpdated {
                id,
                title,
                status,
                output_preview,
                diff,
            });
        }
        "plan" => {
            if let Some(entries) = update.get("entries").and_then(Value::as_array) {
                let steps = entries
                    .iter()
                    .filter_map(|e| {
                        Some(PlanStep {
                            content: e.get("content")?.as_str()?.to_string(),
                            status: e
                                .get("status")
                                .and_then(Value::as_str)
                                .unwrap_or("pending")
                                .to_string(),
                        })
                    })
                    .collect();
                out.push(SessionEvent::PlanUpdated(steps));
            }
        }
        "current_mode_update" => {
            if let Some(mode_id) = update
                .get("currentModeId")
                .or_else(|| update.get("modeId"))
                .and_then(Value::as_str)
            {
                out.push(SessionEvent::CurrentModeChanged(mode_id.to_string()));
            }
        }
        "config_option_update" => {
            if let Some(arr) = update.get("configOptions").and_then(Value::as_array) {
                out.push(SessionEvent::ConfigOptionsUpdated(parse_config_options(arr)));
            }
        }
        "available_commands_update" => {
            if let Some(arr) = update
                .get("availableCommands")
                .or_else(|| update.get("commands"))
                .and_then(Value::as_array)
            {
                let cmds = parse_remote_commands(arr);
                out.push(SessionEvent::AvailableCommandsUpdated(cmds));
            }
        }
        "session_info_update" | "usage_update" => {
            let (credits_delta, credits_total) = extract_credits(update);
            let kiro_meta = update.pointer("/_meta/kiro");
            let context_pct = kiro_meta
                .and_then(|k| {
                    k.pointer("/contextUsage/usagePercentage")
                        .or_else(|| k.get("usagePercentage"))
                })
                .or_else(|| update.get("contextUsagePercentage"))
                .and_then(Value::as_f64)
                .map(|v| v as f32);

            let breakdown = kiro_meta.and_then(parse_context_breakdown);
            if credits_delta.is_some()
                || credits_total.is_some()
                || context_pct.is_some()
                || breakdown.is_some()
            {
                out.push(SessionEvent::MetadataUpdated {
                    credits_delta,
                    credits_total,
                    context_pct,
                    breakdown,
                });
            }
        }
        _ => {
            let (credits_delta, credits_total) = extract_credits(update);
            if credits_delta.is_some() || credits_total.is_some() {
                out.push(SessionEvent::MetadataUpdated {
                    credits_delta,
                    credits_total,
                    context_pct: None,
                    breakdown: None,
                });
            }
        }
    }
}

fn parse_config_options(arr: &[Value]) -> Vec<AcpConfigOption> {
    let mut list = Vec::new();
    for item in arr {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_string();
        let category = item
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_string();
        let current_value = item
            .get("currentValue")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut options = Vec::new();
        if let Some(opts) = item.get("options").and_then(Value::as_array) {
            for o in opts {
                if let Some(val) = o.get("value").and_then(Value::as_str) {
                    options.push(parse_select_choice(o, val));
                } else if let Some(group_opts) = o.get("options").and_then(Value::as_array) {
                    for go in group_opts {
                        if let Some(val) = go.get("value").and_then(Value::as_str) {
                            options.push(parse_select_choice(go, val));
                        }
                    }
                }
            }
        }
        list.push(AcpConfigOption {
            id: id.to_string(),
            name,
            category,
            current_value,
            options,
        });
    }
    list
}

fn parse_select_choice(o: &Value, val: &str) -> AcpSelectChoice {
    let rate_multiplier = o
        .pointer("/_meta/kiro/rateMultiplier")
        .and_then(Value::as_f64);
    let effort_levels = o
        .pointer("/_meta/kiro/effortLevels")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    AcpSelectChoice {
        value: val.to_string(),
        name: o
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(val)
            .to_string(),
        description: o
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        rate_multiplier,
        effort_levels,
    }
}

fn parse_context_breakdown(kiro_meta: &Value) -> Option<ContextBreakdown> {
    let bd = kiro_meta.get("breakdown")?;
    let usage_pct = kiro_meta
        .pointer("/contextUsage/usagePercentage")
        .or_else(|| kiro_meta.get("usagePercentage"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    let threshold_pct = kiro_meta
        .pointer("/contextUsage/summarizationThreshold")
        .or_else(|| kiro_meta.get("summarizationThreshold"))
        .and_then(Value::as_f64)
        .unwrap_or(80.0) as f32;

    let builtin_tool_tokens = bd
        .pointer("/tools/builtin/tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mcp_tool_tokens = bd
        .pointer("/tools/mcp/tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let prompt_tokens = bd
        .pointer("/yourPrompts/tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let response_tokens = bd
        .pointer("/kiroResponses/tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let memory_tokens = bd
        .pointer("/memory/tokens")
        .and_then(Value::as_u64)
        .unwrap_or(0);

    let mut matched_files = Vec::new();
    if let Some(items) = bd
        .pointer("/contextFiles/items")
        .and_then(Value::as_array)
    {
        for it in items {
            if let Some(name) = it.get("name").and_then(Value::as_str) {
                let tokens = it.get("tokens").and_then(Value::as_u64).unwrap_or(0);
                let matched = it.get("matched").and_then(Value::as_bool).unwrap_or(false);
                matched_files.push((name.to_string(), tokens, matched));
            }
        }
    }

    Some(ContextBreakdown {
        usage_pct,
        threshold_pct,
        builtin_tool_tokens,
        mcp_tool_tokens,
        prompt_tokens,
        response_tokens,
        memory_tokens,
        matched_files,
    })
}

fn extract_credits(val: &Value) -> (Option<f64>, Option<f64>) {
    // Check explicit total vs delta credit fields across v2 & v3 metadata/usage payloads.
    let total_paths = [
        "/totalCredits",
        "/sessionCredits",
        "/creditsTotal",
        "/creditUsage/total",
        "/creditUsage/sessionTotal",
        "/_meta/kiro/totalCredits",
        "/_meta/kiro/credits/total",
        "/_meta/kiro/metering/totalCredits",
        "/cost/amount",
    ];
    let delta_paths = [
        "/credits",
        "/turnCredits",
        "/creditsUsed",
        "/creditUsage/turn",
        "/creditUsage/credits",
        "/_meta/kiro/credits",
        "/_meta/kiro/turnCredits",
        "/_meta/kiro/metering/credits",
        "/usage/credits",
    ];

    let mut total = None;
    for p in total_paths {
        if let Some(n) = val.pointer(p).and_then(Value::as_f64) {
            total = Some(n);
            break;
        }
    }
    let mut delta = None;
    // Kiro v3 turn_completion: `_meta.kiro.promptTurnSummaries: [{"unit": "credit", "usage": 0.0847}]`
    if let Some(arr) = val
        .pointer("/_meta/kiro/promptTurnSummaries")
        .or_else(|| val.get("promptTurnSummaries"))
        .and_then(Value::as_array)
    {
        let mut sum = 0.0;
        let mut found = false;
        for item in arr {
            let unit = item
                .get("unit")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            if unit.contains("credit")
                && let Some(u) = item.get("usage").and_then(Value::as_f64)
            {
                sum += u;
                found = true;
            }
        }
        if found {
            delta = Some(sum);
        }
    }
    // Kiro v3 creditSplit fallback (`main + delegated + auxiliary`)
    if total.is_none()
        && let Some(split) = val
            .pointer("/_meta/kiro/creditSplit")
            .or_else(|| val.get("creditSplit"))
            .and_then(Value::as_object)
    {
        let s: f64 = ["main", "delegated", "auxiliary"]
            .iter()
            .filter_map(|k| split.get(*k).and_then(Value::as_f64))
            .sum();
        if s > 0.0 {
            total = Some(s);
        }
    }
    if delta.is_none() {
        for p in delta_paths {
            if let Some(n) = val.pointer(p).and_then(Value::as_f64) {
                delta = Some(n);
                break;
            }
        }
    }
    (delta, total)
}

fn split_mcp_tool_name(raw_name: &str, title: &str, update: &Value) -> (Option<String>, String) {
    if let Some(srv) = update
        .pointer("/_meta/kiro/mcpServer")
        .or_else(|| update.pointer("/_meta/kiro/serverName"))
        .and_then(Value::as_str)
    {
        return (Some(srv.to_string()), raw_name.to_string());
    }
    for candidate in [raw_name, title] {
        if let Some(rest) = candidate.strip_prefix('@')
            && let Some((srv, tool)) = rest.split_once('/')
        {
            return (Some(srv.to_string()), tool.to_string());
        }
        if let Some(rest) = candidate.strip_prefix("mcp:")
            && let Some((srv, tool)) = rest.split_once('/')
        {
            return (Some(srv.to_string()), tool.to_string());
        }
        if let Some((srv, tool)) = candidate.split_once("___") {
            return (Some(srv.to_string()), tool.to_string());
        }
    }
    (None, raw_name.to_string())
}

fn extract_text_from_content(content: &Value) -> Option<String> {
    if let Some(s) = content.as_str() {
        return Some(s.to_string());
    }
    if let Some(obj) = content.as_object() {
        if let Some(t) = obj.get("text").and_then(Value::as_str) {
            return Some(t.to_string());
        }
        if let Some(inner) = obj.get("content") {
            return extract_text_from_content(inner);
        }
    }
    if let Some(arr) = content.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
            if item_type == "diff" {
                continue;
            }
            if let Some(t) = extract_text_from_content(item)
                && !t.is_empty()
            {
                parts.push(t);
            }
        }
        if !parts.is_empty() {
            return Some(parts.join("\n"));
        }
    }
    None
}

fn extract_diff_from_content(content: &Value) -> Option<FileDiff> {
    if let Some(obj) = content.as_object() {
        if obj.get("type").and_then(Value::as_str) == Some("diff") {
            let path = obj
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("file")
                .to_string();
            let old_text = obj
                .get("oldText")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let new_text = obj
                .get("newText")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            return Some(FileDiff {
                path,
                old_text,
                new_text,
            });
        }
        if let Some(inner) = obj.get("content") {
            return extract_diff_from_content(inner);
        }
    }
    if let Some(arr) = content.as_array() {
        for item in arr {
            if let Some(d) = extract_diff_from_content(item) {
                return Some(d);
            }
        }
    }
    None
}

fn summarize_json_value(val: &Value, max_chars: usize) -> String {
    match val {
        Value::Null => String::new(),
        Value::String(s) => truncate_chars(s, max_chars),
        Value::Object(map) => {
            if map.is_empty() {
                return String::new();
            }
            let pairs: Vec<String> = map
                .iter()
                .take(4)
                .map(|(k, v)| match v {
                    Value::String(s) => format!("{k}: {}", truncate_chars(s, 72)),
                    _ => format!("{k}: {}", truncate_chars(&v.to_string(), 72)),
                })
                .collect();
            truncate_chars(&pairs.join(", "), max_chars)
        }
        other => truncate_chars(&other.to_string(), max_chars),
    }
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_v3_mcp_and_session_info() {
        let mcp_params = json!({
            "sessionId": "sess_1",
            "servers": [
                {
                    "name": "fetch",
                    "status": "connected",
                    "tools": [{"name": "fetch", "description": "Fetch URL", "disabled": false}],
                    "_meta": {"kiro": {"resource": {"layer": "user-local"}}}
                }
            ]
        });
        let evs = map_notification("_kiro/mcp/status", &mcp_params);
        assert_eq!(evs.len(), 1);
        match &evs[0] {
            SessionEvent::McpStatusSnapshot(list) => {
                assert_eq!(list.len(), 1);
                assert_eq!(list[0].name, "fetch");
                assert_eq!(list[0].status, "connected");
                assert_eq!(list[0].scope, "global");
                assert_eq!(list[0].tools.len(), 1);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        let info_params = json!({
            "sessionId": "sess_1",
            "update": {
                "sessionUpdate": "session_info_update",
                "_meta": {
                    "kiro": {
                        "credits": 0.42,
                        "contextUsage": {"usagePercentage": 27.5, "summarizationThreshold": 80},
                        "breakdown": {
                            "tools": {"builtin": {"tokens": 6000}, "mcp": {"tokens": 1200}},
                            "yourPrompts": {"tokens": 500},
                            "kiroResponses": {"tokens": 900},
                            "contextFiles": {
                                "items": [{"name": "~/.kiro/skills/test/SKILL.md", "tokens": 150, "matched": true}]
                            }
                        }
                    }
                }
            }
        });
        let evs2 = map_notification("session/update", &info_params);
        assert_eq!(evs2.len(), 1);
        match &evs2[0] {
            SessionEvent::MetadataUpdated {
                credits_delta,
                context_pct,
                breakdown,
                ..
            } => {
                assert_eq!(*credits_delta, Some(0.42));
                assert_eq!(*context_pct, Some(27.5));
                let bd = breakdown.as_ref().expect("breakdown");
                assert_eq!(bd.mcp_tool_tokens, 1200);
                assert_eq!(bd.matched_files.len(), 1);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn parses_tool_call_with_mcp_prefix_and_diff() {
        let params = json!({
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc_1",
                "title": "@postgres/query",
                "kind": "execute",
                "status": "in_progress",
                "rawInput": {"sql": "SELECT 1"},
                "content": [
                    {"type": "diff", "path": "src/lib.rs", "oldText": "a\n", "newText": "b\n"}
                ]
            }
        });
        let evs = map_notification("session/update", &params);
        assert_eq!(evs.len(), 1);
        match &evs[0] {
            SessionEvent::ToolCallStarted {
                mcp_server,
                name,
                diff,
                ..
            } => {
                assert_eq!(mcp_server.as_deref(), Some("postgres"));
                assert_eq!(name, "query");
                assert!(diff.is_some());
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn parses_v3_prompt_turn_summaries_credits_and_thoughts() {
        let turn_comp = json!({
            "update": {
                "sessionUpdate": "session_info_update",
                "_meta": {
                    "kiro": {
                        "kind": "turn_completion",
                        "promptTurnSummaries": [
                            {"unit": "credit", "unitPlural": "credits", "usage": 0.0847}
                        ]
                    }
                }
            }
        });
        let evs = map_notification("session/update", &turn_comp);
        assert_eq!(evs.len(), 1);
        match &evs[0] {
            SessionEvent::MetadataUpdated { credits_delta, .. } => {
                assert!((credits_delta.unwrap() - 0.0847).abs() < 1e-6);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let thought_frame = json!({
            "update": {
                "sessionUpdate": "agent_thought_chunk",
                "content": {"type": "text", "text": "Analyzing my-app worktrees..."}
            }
        });
        let evs2 = map_notification("session/update", &thought_frame);
        assert!(matches!(&evs2[0], SessionEvent::ThoughtDelta(t) if t.contains("my-app")));
    }
}
