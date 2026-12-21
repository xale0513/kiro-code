use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};

use crate::kiro_fs::scanner::ItemScope;

#[derive(Debug, Clone)]
pub struct McpConfiguredServer {
    pub name: String,
    pub scope: ItemScope,
    pub source_path: PathBuf,
    pub transport_summary: String,
    pub disabled: bool,
    pub auto_approve: Vec<String>,
    pub disabled_tools: Vec<String>,
}

pub fn scan_mcp_configs(worktree: &Path, global_kiro: &Path) -> Vec<McpConfiguredServer> {
    let candidates = [
        (worktree.join(".kiro").join("settings").join("mcp.json"), ItemScope::Local),
        (worktree.join(".kiro").join("mcp.json"), ItemScope::Local),
        (worktree.join("mcp.json"), ItemScope::Local),
        (global_kiro.join("settings").join("mcp.json"), ItemScope::Global),
    ];

    let mut out = Vec::new();
    let mut seen_files = HashSet::new();
    for (path, scope) in candidates {
        if !path.exists() {
            continue;
        }
        let canon = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen_files.insert(canon) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(root) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(servers) = root.get("mcpServers").and_then(Value::as_object) else {
            continue;
        };
        for (name, cfg) in servers {
            let disabled = cfg
                .get("disabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let transport_summary = if let Some(url) = cfg.get("url").and_then(Value::as_str) {
                format!("http: {url}")
            } else if let Some(cmd) = cfg.get("command").and_then(Value::as_str) {
                let args: Vec<&str> = cfg
                    .get("args")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).take(2).collect())
                    .unwrap_or_default();
                if args.is_empty() {
                    format!("stdio: {cmd}")
                } else {
                    format!("stdio: {cmd} {}", args.join(" "))
                }
            } else {
                "custom".to_string()
            };
            let auto_approve = cfg
                .get("autoApprove")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let disabled_tools = cfg
                .get("disabledTools")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();

            out.push(McpConfiguredServer {
                name: name.clone(),
                scope,
                source_path: path.clone(),
                transport_summary,
                disabled,
                auto_approve,
                disabled_tools,
            });
        }
    }
    out
}

/// Atomically toggles `mcpServers.<name>.disabled` in `source_path` without losing unknown fields.
/// Returns the new `disabled` boolean value.
pub fn toggle_mcp_server_disabled(source_path: &Path, server_name: &str) -> Result<bool> {
    let raw = fs::read_to_string(source_path)
        .with_context(|| format!("failed to read {}", source_path.display()))?;
    let mut root: Value = serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse JSON in {}", source_path.display()))?;

    let servers = root
        .get_mut("mcpServers")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| anyhow!("missing `mcpServers` object in {}", source_path.display()))?;

    let srv = servers
        .get_mut(server_name)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| {
            anyhow!(
                "server `{server_name}` not found in {}",
                source_path.display()
            )
        })?;

    let currently_disabled = srv
        .get("disabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let next_disabled = !currently_disabled;
    srv.insert("disabled".to_string(), json!(next_disabled));

    let formatted = serde_json::to_string_pretty(&root)?;
    let tmp_path = source_path.with_extension("json.tmp");
    fs::write(&tmp_path, format!("{formatted}\n"))
        .with_context(|| format!("failed to write temp file {}", tmp_path.display()))?;
    fs::rename(&tmp_path, source_path)
        .with_context(|| format!("failed to atomically replace {}", source_path.display()))?;

    Ok(next_disabled)
}

/// Atomically toggles a single `tool_name` inside `mcpServers.<server_name>.disabledTools` in `source_path`.
/// Returns `true` if the tool is now DISABLED, `false` if now ENABLED.
pub fn toggle_mcp_tool_disabled(
    source_path: &Path,
    server_name: &str,
    tool_name: &str,
) -> Result<bool> {
    toggle_mcp_tool_in_array_field(source_path, server_name, "disabledTools", tool_name)
}

/// Atomically toggles a single `tool_name` inside `mcpServers.<server_name>.autoApprove` in `source_path`.
/// Returns `true` if the tool is now in `autoApprove`, `false` if removed.
pub fn toggle_mcp_tool_auto_approve(
    source_path: &Path,
    server_name: &str,
    tool_name: &str,
) -> Result<bool> {
    toggle_mcp_tool_in_array_field(source_path, server_name, "autoApprove", tool_name)
}

fn toggle_mcp_tool_in_array_field(
    source_path: &Path,
    server_name: &str,
    field_name: &str,
    tool_name: &str,
) -> Result<bool> {
    let raw = fs::read_to_string(source_path)
        .with_context(|| format!("failed to read {}", source_path.display()))?;
    let mut root: Value = serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse JSON in {}", source_path.display()))?;

    let servers = root
        .get_mut("mcpServers")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| anyhow!("missing `mcpServers` object in {}", source_path.display()))?;

    let srv = servers
        .get_mut(server_name)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| {
            anyhow!(
                "server `{server_name}` not found in {}",
                source_path.display()
            )
        })?;

    let mut current: Vec<String> = srv
        .get(field_name)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let now_present = if let Some(pos) = current.iter().position(|t| t == tool_name) {
        current.remove(pos);
        false
    } else {
        current.push(tool_name.to_string());
        true
    };

    srv.insert(field_name.to_string(), json!(current));

    let formatted = serde_json::to_string_pretty(&root)?;
    let tmp_path = source_path.with_extension("json.tmp");
    fs::write(&tmp_path, format!("{formatted}\n"))
        .with_context(|| format!("failed to write temp file {}", tmp_path.display()))?;
    fs::rename(&tmp_path, source_path)
        .with_context(|| format!("failed to atomically replace {}", source_path.display()))?;

    Ok(now_present)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_toggle_preserves_other_fields() {
        let dir = std::env::temp_dir().join(format!("kiro_code_mcp_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("mcp.json");
        fs::write(
            &file,
            r#"{
  "mcpServers": {
    "postgres": {
      "command": "uvx",
      "args": ["mcp-postgres"],
      "env": { "DB": "${DATABASE_URL}" },
      "autoApprove": ["query"],
      "disabled": false
    }
  }
}"#,
        )
        .unwrap();

        let now_disabled = toggle_mcp_server_disabled(&file, "postgres").unwrap();
        assert!(now_disabled);

        let updated: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(updated["mcpServers"]["postgres"]["disabled"], json!(true));
        assert_eq!(
            updated["mcpServers"]["postgres"]["env"]["DB"],
            json!("${DATABASE_URL}")
        );
        assert_eq!(
            updated["mcpServers"]["postgres"]["autoApprove"],
            json!(["query"])
        );

        let tool_disabled = toggle_mcp_tool_disabled(&file, "postgres", "drop_table").unwrap();
        assert!(tool_disabled);
        let updated2: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(
            updated2["mcpServers"]["postgres"]["disabledTools"],
            json!(["drop_table"])
        );
        let tool_disabled_again =
            toggle_mcp_tool_disabled(&file, "postgres", "drop_table").unwrap();
        assert!(!tool_disabled_again);

        let _ = fs::remove_dir_all(&dir);
    }
}
