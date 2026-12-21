use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::config::AppConfig;

/// Interactive top-level subcommands that shouldn't be run non-interactively via `.output()`.
pub const INTERACTIVE_CLI_COMMANDS: &[&str] = &["chat", "login", "logout", "crew", "issue", "acp"];

/// Top-level subcommands that shouldn't be surfaced as standalone `/cmd` entries in the popup.
const HIDDEN_TOP_LEVEL_COMMANDS: &[&str] = &["help", "chat", "acp"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredSubcommand {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredCommand {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub subcommands: Vec<DiscoveredSubcommand>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliCapabilities {
    pub version: String,
    #[serde(default)]
    pub bin_fingerprint: String,
    #[serde(default)]
    pub commands: Vec<DiscoveredCommand>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliDiff {
    pub prev_version: String,
    pub new_version: String,
    pub added_commands: Vec<String>,
    pub added_subcommands: Vec<String>,
}

impl CliCapabilities {
    pub fn find_command(&self, name: &str) -> Option<&DiscoveredCommand> {
        self.commands
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }

    pub fn has_subcommand(&self, cmd: &str, sub: &str) -> bool {
        self.find_command(cmd)
            .map(|c| {
                c.subcommands
                    .iter()
                    .any(|s| s.name.eq_ignore_ascii_case(sub) && s.name != "help")
            })
            .unwrap_or(false)
    }

    pub fn is_hidden_top_level(name: &str) -> bool {
        HIDDEN_TOP_LEVEL_COMMANDS
            .iter()
            .any(|h| h.eq_ignore_ascii_case(name))
    }

    pub fn is_interactive(name: &str) -> bool {
        INTERACTIVE_CLI_COMMANDS
            .iter()
            .any(|h| h.eq_ignore_ascii_case(name))
    }

    pub fn cache_path() -> PathBuf {
        AppConfig::data_dir().join("cli_capabilities.json")
    }

    pub fn load_cached() -> Option<Self> {
        Self::load_from(&Self::cache_path())
    }

    pub fn load_from(path: &Path) -> Option<Self> {
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn save_cached(&self) -> anyhow::Result<()> {
        self.save_to(&Self::cache_path())
    }

    pub fn save_to(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let payload = serde_json::to_string_pretty(self)?;
        fs::write(&tmp, payload)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Computes newly added commands/subcommands compared to a previous snapshot.
    pub fn diff_since(&self, prev: &Self) -> Option<CliDiff> {
        if prev.version.is_empty() || self.version.is_empty() {
            return None;
        }
        let prev_cmds: BTreeMap<&str, &DiscoveredCommand> = prev
            .commands
            .iter()
            .map(|c| (c.name.as_str(), c))
            .collect();

        let mut added_commands = Vec::new();
        let mut added_subcommands = Vec::new();

        for cmd in &self.commands {
            if Self::is_hidden_top_level(&cmd.name) {
                continue;
            }
            match prev_cmds.get(cmd.name.as_str()) {
                None => added_commands.push(format!("/{}", cmd.name)),
                Some(old) => {
                    for sub in &cmd.subcommands {
                        if sub.name == "help" {
                            continue;
                        }
                        if !old.subcommands.iter().any(|s| s.name == sub.name) {
                            added_subcommands.push(format!("/{} {}", cmd.name, sub.name));
                        }
                    }
                }
            }
        }

        if prev.version == self.version && added_commands.is_empty() && added_subcommands.is_empty()
        {
            return None;
        }

        Some(CliDiff {
            prev_version: prev.version.clone(),
            new_version: self.version.clone(),
            added_commands,
            added_subcommands,
        })
    }
}

/// Discovers the installed `kiro-cli` version and its top-level/nested subcommands via `--help`.
/// Reuses the on-disk cache unless `force` is true or the version / binary fingerprint changed.
pub async fn discover_cli_capabilities(kiro_bin: &str, force: bool) -> Option<CliCapabilities> {
    let version = read_cli_version(kiro_bin).await?;
    let fingerprint = binary_fingerprint(kiro_bin);

    if !force
        && let Some(cached) = CliCapabilities::load_cached()
        && cached.version == version
        && !fingerprint.is_empty()
        && cached.bin_fingerprint == fingerprint
        && !cached.commands.is_empty()
    {
        return Some(cached);
    }

    let top_help = run_help_with_timeout(kiro_bin, &["--help"]).await?;
    let top_entries = parse_clap_commands_section(&top_help);

    let mut commands = Vec::with_capacity(top_entries.len());
    for (name, description) in top_entries {
        let subcommands = if should_probe_subcommands(&name) {
            if let Some(sub_help) = run_help_with_timeout(kiro_bin, &[&name, "--help"]).await {
                parse_clap_commands_section(&sub_help)
                    .into_iter()
                    .filter(|(sn, _)| sn != "help")
                    .map(|(sn, sd)| DiscoveredSubcommand {
                        name: sn,
                        description: sd,
                    })
                    .collect()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        commands.push(DiscoveredCommand {
            name,
            description,
            subcommands,
        });
    }

    let caps = CliCapabilities {
        version,
        bin_fingerprint: fingerprint,
        commands,
    };
    let _ = caps.save_cached();
    Some(caps)
}

fn should_probe_subcommands(name: &str) -> bool {
    !matches!(
        name,
        "help" | "chat" | "acp" | "login" | "logout" | "whoami" | "profile" | "diagnostic"
            | "issue" | "update"
    )
}

async fn read_cli_version(kiro_bin: &str) -> Option<String> {
    let out = run_help_with_timeout(kiro_bin, &["--version"]).await?;
    let first_line = out.lines().next()?.trim();
    if first_line.is_empty() {
        return None;
    }
    // `kiro-cli 3.12.0` -> `3.12.0`
    let ver = first_line
        .split_whitespace()
        .last()
        .unwrap_or(first_line)
        .trim_start_matches('v')
        .to_string();
    Some(ver)
}

async fn run_help_with_timeout(kiro_bin: &str, args: &[&str]) -> Option<String> {
    let fut = Command::new(kiro_bin).args(args).output();
    let out = tokio::time::timeout(Duration::from_secs(3), fut)
        .await
        .ok()?
        .ok()?;
    let text = if !out.stdout.is_empty() {
        String::from_utf8_lossy(&out.stdout).to_string()
    } else {
        String::from_utf8_lossy(&out.stderr).to_string()
    };
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn binary_fingerprint(kiro_bin: &str) -> String {
    let resolved = resolve_binary_path(kiro_bin);
    let Some(path) = resolved else {
        return String::new();
    };
    let Ok(meta) = fs::metadata(&path) else {
        return String::new();
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{}:{}:{}", path.display(), meta.len(), mtime)
}

fn resolve_binary_path(kiro_bin: &str) -> Option<PathBuf> {
    let p = Path::new(kiro_bin);
    if p.is_absolute() || kiro_bin.contains('/') {
        return fs::canonicalize(p).ok().or_else(|| Some(p.to_path_buf()));
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(kiro_bin);
        if candidate.is_file() {
            return fs::canonicalize(&candidate).ok().or(Some(candidate));
        }
    }
    None
}

/// Parses a `Commands:` (or `Subcommands:`) section from standard clap `--help` output,
/// collapsing multi-line wrapped descriptions into a single line.
pub fn parse_clap_commands_section(help: &str) -> Vec<(String, String)> {
    let mut in_commands = false;
    let mut out: Vec<(String, String)> = Vec::new();

    for raw_line in help.lines() {
        let line = raw_line.trim_end();
        let trimmed = line.trim();

        if !in_commands {
            if matches!(trimmed, "Commands:" | "Subcommands:" | "SUBCOMMANDS:") {
                in_commands = true;
            }
            continue;
        }

        if trimmed.is_empty() {
            if !out.is_empty() {
                break;
            }
            continue;
        }

        let indent = line.bytes().take_while(|b| *b == b' ').count();
        if indent == 0 {
            break;
        }

        // Standard clap command line: `  <name>   <description>` (indent 2, 2+ spaces separator)
        if indent <= 3 {
            let rest = &line[indent..];
            let name_end = rest
                .find(|c: char| c.is_whitespace() || c == ',')
                .unwrap_or(rest.len());
            let name = rest[..name_end].trim();
            if name.is_empty()
                || name.starts_with('-')
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                continue;
            }
            // Skip aliases like `  list, ls   ...` and take everything after the gap as description.
            let after_name = &rest[name_end..];
            let desc = if let Some(gap) = after_name.find("  ") {
                after_name[gap..].trim()
            } else {
                after_name.trim_start_matches([',', ' '])
            };
            out.push((name.to_string(), desc.to_string()));
        } else if let Some(last) = out.last_mut() {
            // Wrapped continuation line for the previous command's description.
            if !last.1.is_empty() {
                last.1.push(' ');
            }
            last.1.push_str(trimmed);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_HELP: &str = r#"
Usage: kiro-cli [OPTIONS] [COMMAND]

Commands:
  agent         Manage agents
  mcp           Model Context Protocol (MCP)
  integrations  Manage system
                integrations
  new-tool      A shiny new feature
  help          Print this message or the help of the given subcommand(s)

Options:
  -v, --verbose...  Increase logging verbosity
  -h, --help        Print help
"#;

    #[test]
    fn parses_clap_commands_with_multiline_descriptions() {
        let cmds = parse_clap_commands_section(SAMPLE_HELP);
        assert_eq!(cmds.len(), 5);
        assert_eq!(cmds[0], ("agent".into(), "Manage agents".into()));
        assert_eq!(
            cmds[2],
            ("integrations".into(), "Manage system integrations".into())
        );
        assert_eq!(cmds[3], ("new-tool".into(), "A shiny new feature".into()));
    }

    #[test]
    fn computes_diff_for_new_commands_and_subcommands() {
        let old = CliCapabilities {
            version: "3.11.0".into(),
            bin_fingerprint: "a".into(),
            commands: vec![DiscoveredCommand {
                name: "agent".into(),
                description: "Manage agents".into(),
                subcommands: vec![DiscoveredSubcommand {
                    name: "list".into(),
                    description: "List".into(),
                }],
            }],
        };
        let new = CliCapabilities {
            version: "3.12.0".into(),
            bin_fingerprint: "b".into(),
            commands: vec![
                DiscoveredCommand {
                    name: "agent".into(),
                    description: "Manage agents".into(),
                    subcommands: vec![
                        DiscoveredSubcommand {
                            name: "list".into(),
                            description: "List".into(),
                        },
                        DiscoveredSubcommand {
                            name: "export".into(),
                            description: "Export".into(),
                        },
                    ],
                },
                DiscoveredCommand {
                    name: "crew".into(),
                    description: "Launch Crew".into(),
                    subcommands: vec![],
                },
            ],
        };
        let diff = new.diff_since(&old).expect("expected diff");
        assert_eq!(diff.prev_version, "3.11.0");
        assert_eq!(diff.new_version, "3.12.0");
        assert_eq!(diff.added_commands, vec!["/crew"]);
        assert_eq!(diff.added_subcommands, vec!["/agent export"]);
        assert!(new.diff_since(&new).is_none());
    }
}
