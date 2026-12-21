use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::config::AppConfig;
use crate::kiro_fs::mcp::{McpConfiguredServer, scan_mcp_configs};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemScope {
    Local,
    Global,
}

impl ItemScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Global => "global",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AgentFileItem {
    pub name: String,
    pub description: String,
    pub model: Option<String>,
    pub tools: Vec<String>,
    pub mcp_servers: Vec<String>,
    pub scope: ItemScope,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct SkillFileItem {
    pub name: String,
    pub description: String,
    pub scope: ItemScope,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct SteeringFileItem {
    pub name: String,
    pub inclusion: String,
    pub file_match: Option<String>,
    pub scope: ItemScope,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct HookFileItem {
    pub name: String,
    pub trigger: String,
    pub action: String,
    pub enabled: bool,
    pub scope: ItemScope,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct KiroCatalog {
    pub agents: Vec<AgentFileItem>,
    pub skills: Vec<SkillFileItem>,
    pub steering: Vec<SteeringFileItem>,
    pub hooks: Vec<HookFileItem>,
    pub mcp_servers: Vec<McpConfiguredServer>,
}

impl KiroCatalog {
    pub fn scan(worktree: &Path) -> Self {
        let local_kiro = worktree.join(".kiro");
        let global_kiro = AppConfig::kiro_global_dir();
        let home_agents_skills = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".agents")
            .join("skills");

        let mut agents = Vec::new();
        scan_agents_dir(&local_kiro.join("agents"), ItemScope::Local, &mut agents);
        scan_agents_dir(&global_kiro.join("agents"), ItemScope::Global, &mut agents);

        let mut skills = Vec::new();
        let mut seen_skills = HashSet::new();
        scan_skills_dir(
            &local_kiro.join("skills"),
            ItemScope::Local,
            &mut skills,
            &mut seen_skills,
        );
        scan_skills_dir(
            &worktree.join(".agents").join("skills"),
            ItemScope::Local,
            &mut skills,
            &mut seen_skills,
        );
        scan_skills_dir(
            &global_kiro.join("skills"),
            ItemScope::Global,
            &mut skills,
            &mut seen_skills,
        );
        scan_skills_dir(
            &home_agents_skills,
            ItemScope::Global,
            &mut skills,
            &mut seen_skills,
        );

        let mut steering = Vec::new();
        scan_steering_dir(
            &local_kiro.join("steering"),
            ItemScope::Local,
            &mut steering,
        );
        scan_steering_dir(
            &global_kiro.join("steering"),
            ItemScope::Global,
            &mut steering,
        );

        let mut hooks = Vec::new();
        scan_hooks_dir(&local_kiro.join("hooks"), ItemScope::Local, &mut hooks);
        scan_hooks_dir(&global_kiro.join("hooks"), ItemScope::Global, &mut hooks);

        let mcp_servers = scan_mcp_configs(worktree, &global_kiro);

        Self {
            agents,
            skills,
            steering,
            hooks,
            mcp_servers,
        }
    }
}

fn scan_agents_dir(dir: &Path, scope: ItemScope, out: &mut Vec<AgentFileItem>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    paths.sort();

    for path in paths {
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if ext != "json" && ext != "md" {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("agent")
            .to_string();
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        if ext == "json" {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                let name = val
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&stem)
                    .to_string();
                let description = val
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let model = val
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let tools = val
                    .get("tools")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let mcp_servers = val
                    .get("mcpServers")
                    .and_then(|v| {
                        v.as_object().map(|m| m.keys().cloned().collect()).or_else(|| {
                            v.as_array().map(|a| {
                                a.iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect()
                            })
                        })
                    })
                    .unwrap_or_default();
                out.push(AgentFileItem {
                    name,
                    description,
                    model,
                    tools,
                    mcp_servers,
                    scope,
                    path,
                });
            }
        } else {
            let fm = parse_frontmatter(&raw);
            let name = fm.get("name").cloned().unwrap_or(stem);
            let description = fm.get("description").cloned().unwrap_or_default();
            let model = fm.get("model").cloned();
            out.push(AgentFileItem {
                name,
                description,
                model,
                tools: Vec::new(),
                mcp_servers: Vec::new(),
                scope,
                path,
            });
        }
    }
}

fn scan_skills_dir(
    dir: &Path,
    scope: ItemScope,
    out: &mut Vec<SkillFileItem>,
    seen: &mut HashSet<PathBuf>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();

    for p in paths {
        let skill_md = if p.is_dir() {
            let candidate = p.join("SKILL.md");
            if candidate.exists() {
                candidate
            } else {
                continue;
            }
        } else if p.extension().and_then(|e| e.to_str()) == Some("md") {
            p
        } else {
            continue;
        };

        let canon = fs::canonicalize(&skill_md).unwrap_or_else(|_| skill_md.clone());
        if !seen.insert(canon) {
            continue;
        }
        let fallback_name = skill_md
            .parent()
            .and_then(|par| {
                if par == dir {
                    skill_md.file_stem()
                } else {
                    par.file_name()
                }
            })
            .and_then(|s| s.to_str())
            .unwrap_or("skill")
            .to_string();

        let raw = fs::read_to_string(&skill_md).unwrap_or_default();
        let fm = parse_frontmatter(&raw);
        let name = fm.get("name").cloned().unwrap_or(fallback_name);
        let description = fm
            .get("description")
            .cloned()
            .unwrap_or_else(|| first_body_line(&raw));
        out.push(SkillFileItem {
            name,
            description,
            scope,
            path: skill_md,
        });
    }
}

fn scan_steering_dir(dir: &Path, scope: ItemScope, out: &mut Vec<SteeringFileItem>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("md"))
        .collect();
    paths.sort();

    for path in paths {
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("steering")
            .to_string();
        let raw = fs::read_to_string(&path).unwrap_or_default();
        let fm = parse_frontmatter(&raw);
        let inclusion = fm
            .get("inclusion")
            .cloned()
            .unwrap_or_else(|| "always".to_string());
        let file_match = fm
            .get("fileMatchPattern")
            .or_else(|| fm.get("fileMatch"))
            .cloned();
        out.push(SteeringFileItem {
            name,
            inclusion,
            file_match,
            scope,
            path,
        });
    }
}

fn scan_hooks_dir(dir: &Path, scope: ItemScope, out: &mut Vec<HookFileItem>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    paths.sort();

    for path in paths {
        let fallback_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("hook")
            .to_string();
        let raw = fs::read_to_string(&path).unwrap_or_default();
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            let name = val
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&fallback_name)
                .to_string();
            let enabled = val
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let trigger = val
                .pointer("/when/type")
                .or_else(|| val.get("trigger"))
                .or_else(|| val.get("event"))
                .and_then(Value::as_str)
                .unwrap_or("event")
                .to_string();
            let action = val
                .pointer("/then/type")
                .or_else(|| val.pointer("/then/command"))
                .or_else(|| val.get("command"))
                .and_then(Value::as_str)
                .unwrap_or("action")
                .to_string();
            out.push(HookFileItem {
                name,
                trigger,
                action,
                enabled,
                scope,
                path,
            });
        } else {
            out.push(HookFileItem {
                name: fallback_name,
                trigger: "script".to_string(),
                action: first_body_line(&raw),
                enabled: true,
                scope,
                path,
            });
        }
    }
}

fn parse_frontmatter(raw: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let trimmed = raw.trim_start();
    let Some(after_open) = trimmed.strip_prefix("---") else {
        return map;
    };
    let after_newline = after_open.strip_prefix('\n').or_else(|| after_open.strip_prefix("\r\n"));
    let Some(body) = after_newline else {
        return map;
    };
    let Some((fm_block, _)) = body.split_once("\n---") else {
        return map;
    };
    for line in fm_block.lines() {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_string();
            let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
            if !key.is_empty() && !val.is_empty() {
                map.insert(key, val);
            }
        }
    }
    map
}

fn first_body_line(raw: &str) -> String {
    let mut in_fm = false;
    for (idx, line) in raw.lines().enumerate() {
        let t = line.trim();
        if idx == 0 && t == "---" {
            in_fm = true;
            continue;
        }
        if in_fm {
            if t == "---" {
                in_fm = false;
            }
            continue;
        }
        let cleaned = t.trim_start_matches('#').trim();
        if !cleaned.is_empty() {
            return cleaned.chars().take(100).collect();
        }
    }
    String::new()
}
