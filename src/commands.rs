#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalCommand {
    WorktreeList,
    WorktreeCreateOrSwitch {
        name: String,
        from_base: Option<String>,
        open_term: bool,
        carry_context: bool,
    },
    WorktreeSwitch {
        query: String,
    },
    WorktreeRemove {
        target: Option<String>,
        force: bool,
    },
    WorktreeOpenModal,
    WorktreeTerm,
    WorktreeDiff {
        base: Option<String>,
    },
    SwitchAgent(Option<String>),
    AgentCliSubcommand(Vec<String>),
    SwitchModel(Option<String>),
    SwitchEffort(Option<String>),
    ToggleAutopilot(Option<bool>),
    OpenAllConfigOptions,
    McpOpen,
    McpTools(Option<String>),
    McpToggle(String),
    McpCliSubcommand(Vec<String>),
    OpenSkills,
    OpenCredits,
    OpenLogs,
    ToggleThoughts,
    ToggleMouseCapture,
    NewSession,
    ForkSession,
    RenameSession(String),
    RecapSession,
    ExportSession(Option<String>),
    MemoryAction(Vec<String>),
    WorkflowsList,
    PowersCli(Vec<String>),
    SettingsCli(Vec<String>),
    KiroCliInfo(Vec<String>), // whoami, profile, diagnostic, or any dynamically discovered CLI cmd
    KiroCliUpdate(Vec<String>),
    RefreshCliCapabilities,
    ResizePane {
        target: String,
        cols: u16,
    },
    ProjectAdd {
        path: Option<String>,
        name: Option<String>,
    },
    ProjectRename(String),
    ProjectRemove,
    EnvNew {
        name: Option<String>,
        is_worktree: Option<bool>,
    },
    EnvRename(String),
    EnvRemove {
        force: bool,
    },
    SaveWorkspaceState,
    ViewChat,
    NewChatTab(Option<String>),
    RenameChatTab(String),
    CloseChatTab,
    ViewGit,
    ViewTerm,
    NewTermTab(Option<String>),
    RenameTermTab(String),
    CloseTermTab,
    RestartSession,
    StopSession,
    ResumeSession(Option<String>),
    CompactSession,
    ClearChat,
    ShowHelp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashParseResult {
    NotSlash,
    Local(LocalCommand),
    ForwardToAcp(String),
}

pub struct SlashSuggestion {
    pub cmd: &'static str,
    pub execute_on_enter: bool,
    pub desc: &'static str,
}

pub const BUILTIN_SLASH_SUGGESTIONS: &[SlashSuggestion] = &[
    SlashSuggestion {
        cmd: "/project",
        execute_on_enter: true,
        desc: "Open quick project picker / switcher (Ctrl+P · auto-discovers git repos)",
    },
    SlashSuggestion {
        cmd: "/project add ",
        execute_on_enter: false,
        desc: "Add another git repo as a project (`<path> [name]`)",
    },
    SlashSuggestion {
        cmd: "/env new",
        execute_on_enter: true,
        desc: "Create named environment (`Branch` or `Worktree`) in active project",
    },
    SlashSuggestion {
        cmd: "/chat new",
        execute_on_enter: true,
        desc: "Open a new named chat tab (`/chat new [title]`)",
    },
    SlashSuggestion {
        cmd: "/chat rename ",
        execute_on_enter: false,
        desc: "Rename current chat tab & sync with Kiro session",
    },
    SlashSuggestion {
        cmd: "/term new",
        execute_on_enter: true,
        desc: "Open a new named PTY terminal tab (`/term new [title]`)",
    },
    SlashSuggestion {
        cmd: "/wt",
        execute_on_enter: true,
        desc: "Switch or create git worktree & Kiro session (`/wt <branch>`)",
    },
    SlashSuggestion {
        cmd: "/worktree ",
        execute_on_enter: false,
        desc: "Create worktree with flags (`<branch> --from <base> --term --carry`)",
    },
    SlashSuggestion {
        cmd: "/agent",
        execute_on_enter: true,
        desc: "Switch agent/mode or run `create | upgrade | set-default | validate`",
    },
    SlashSuggestion {
        cmd: "/model",
        execute_on_enter: true,
        desc: "Interactive model picker with credit rates & thinking info",
    },
    SlashSuggestion {
        cmd: "/effort",
        execute_on_enter: true,
        desc: "Select thinking / reasoning effort level",
    },
    SlashSuggestion {
        cmd: "/autopilot",
        execute_on_enter: true,
        desc: "Toggle Autopilot vs Supervised tool approvals (`/autopilot [on|off]`)",
    },
    SlashSuggestion {
        cmd: "/mcp",
        execute_on_enter: true,
        desc: "Open MCP drawer, browse/toggle tools (`/mcp tools [srv]`), or `add/remove`",
    },
    SlashSuggestion {
        cmd: "/mcp tools",
        execute_on_enter: true,
        desc: "Browse enabled & disabled MCP tools and toggle `disabledTools`",
    },
    SlashSuggestion {
        cmd: "/thoughts",
        execute_on_enter: true,
        desc: "Expand / collapse thinking & tool outputs (Ctrl+O)",
    },
    SlashSuggestion {
        cmd: "/new",
        execute_on_enter: true,
        desc: "Start a fresh Kiro conversation in this worktree",
    },
    SlashSuggestion {
        cmd: "/resume",
        execute_on_enter: true,
        desc: "Session manager: resume (`Enter`), fork (`f`), or delete (`d`) sessions",
    },
    SlashSuggestion {
        cmd: "/fork",
        execute_on_enter: true,
        desc: "Fork current Kiro conversation into a new session branch",
    },
    SlashSuggestion {
        cmd: "/recap",
        execute_on_enter: true,
        desc: "Generate a concise recap of the current Kiro session",
    },
    SlashSuggestion {
        cmd: "/export",
        execute_on_enter: true,
        desc: "Export chat transcript & thoughts to Markdown (`/export [path]`)",
    },
    SlashSuggestion {
        cmd: "/compact",
        execute_on_enter: true,
        desc: "Compact Kiro session context window",
    },
    SlashSuggestion {
        cmd: "/skills",
        execute_on_enter: true,
        desc: "Inspect active & catalog skills and steering docs",
    },
    SlashSuggestion {
        cmd: "/credits",
        execute_on_enter: true,
        desc: "Inspect session/daily credits, context tokens & hooks",
    },
    SlashSuggestion {
        cmd: "/memory",
        execute_on_enter: true,
        desc: "Inspect/sync Kiro memories (`/memory [list | sync | add <note>]`)",
    },
    SlashSuggestion {
        cmd: "/powers",
        execute_on_enter: true,
        desc: "View installed Kiro Powers or `install <name> | uninstall <name>`",
    },
    SlashSuggestion {
        cmd: "/workflows",
        execute_on_enter: true,
        desc: "List Kiro workflows & recipes in this workspace",
    },
    SlashSuggestion {
        cmd: "/settings",
        execute_on_enter: true,
        desc: "View or edit `kiro-cli settings` (`/settings [key] [value]`)",
    },
    SlashSuggestion {
        cmd: "/config",
        execute_on_enter: true,
        desc: "Configure all live ACP session options (autopilot, memory, messaging)",
    },
    SlashSuggestion {
        cmd: "/whoami",
        execute_on_enter: true,
        desc: "Show current `kiro-cli whoami` & AWS/Builder ID login status",
    },
    SlashSuggestion {
        cmd: "/doctor",
        execute_on_enter: true,
        desc: "Run `kiro-cli diagnostic` health checks",
    },
    SlashSuggestion {
        cmd: "/git",
        execute_on_enter: true,
        desc: "Open Git diff, branches & commits view (Alt+2)",
    },
    SlashSuggestion {
        cmd: "/term",
        execute_on_enter: true,
        desc: "Open built-in PTY terminal for this worktree (Alt+3)",
    },
    SlashSuggestion {
        cmd: "/restart",
        execute_on_enter: true,
        desc: "Restart kiro-cli acp process (Ctrl+R)",
    },
    SlashSuggestion {
        cmd: "/logs",
        execute_on_enter: true,
        desc: "Open live ACP JSON-RPC & stderr log drawer",
    },
    SlashSuggestion {
        cmd: "/clear",
        execute_on_enter: true,
        desc: "Clear chat screen",
    },
    SlashSuggestion {
        cmd: "/update",
        execute_on_enter: true,
        desc: "Run `kiro-cli update` (`/update --check`) and auto-refresh new commands",
    },
    SlashSuggestion {
        cmd: "/cli ",
        execute_on_enter: false,
        desc: "Run any `kiro-cli <args...>` command directly (universal passthrough)",
    },
    SlashSuggestion {
        cmd: "/refresh-cli",
        execute_on_enter: true,
        desc: "Re-scan installed `kiro-cli` version & subcommands immediately",
    },
    SlashSuggestion {
        cmd: "/mouse",
        execute_on_enter: true,
        desc: "Toggle mouse capture (ON: click/scroll/drag-copy/nvim · OFF: raw terminal, Alt+M)",
    },
    SlashSuggestion {
        cmd: "/help",
        execute_on_enter: true,
        desc: "Keyboard shortcuts, mouse resize & full kiro-cli guide (F1)",
    },
];

pub fn parse_slash_command(input: &str) -> SlashParseResult {
    let trimmed = input.trim();
    if !trimmed.starts_with('/') {
        return SlashParseResult::NotSlash;
    }

    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.is_empty() || trimmed == "/" {
        return SlashParseResult::Local(LocalCommand::ShowHelp);
    }

    let head = tokens[0].to_lowercase();
    let rest = &tokens[1..];

    match head.as_str() {
        "/worktree" | "/wt" => SlashParseResult::Local(parse_worktree_args(rest)),
        "/agent" | "/agents" | "/mode" => {
            if let Some(&sub) = rest.first()
                && matches!(
                    sub,
                    "list" | "create" | "validate" | "upgrade" | "set-default" | "migrate"
                )
            {
                return SlashParseResult::Local(LocalCommand::AgentCliSubcommand(
                    rest.iter().map(|s| (*s).to_string()).collect(),
                ));
            }
            let target = match rest {
                ["swap", name, ..] => Some((*name).to_string()),
                [name, ..] => Some((*name).to_string()),
                [] => None,
            };
            SlashParseResult::Local(LocalCommand::SwitchAgent(target))
        }
        "/model" | "/models" => SlashParseResult::Local(LocalCommand::SwitchModel(
            rest.first().map(|s| (*s).to_string()),
        )),
        "/effort" => SlashParseResult::Local(LocalCommand::SwitchEffort(
            rest.first().map(|s| (*s).to_string()),
        )),
        "/autopilot" | "/trust" => {
            let explicit = match rest.first().copied() {
                Some("on" | "true" | "1" | "all") => Some(true),
                Some("off" | "false" | "0" | "supervised") => Some(false),
                _ => None,
            };
            SlashParseResult::Local(LocalCommand::ToggleAutopilot(explicit))
        }
        "/config" => SlashParseResult::Local(LocalCommand::OpenAllConfigOptions),
        "/thoughts" | "/thinking" | "/verbose" => {
            SlashParseResult::Local(LocalCommand::ToggleThoughts)
        }
        "/mouse" => SlashParseResult::Local(LocalCommand::ToggleMouseCapture),
        "/mcp" => SlashParseResult::Local(parse_mcp_args(rest)),
        "/new" => SlashParseResult::Local(LocalCommand::NewSession),
        "/fork" => SlashParseResult::Local(LocalCommand::ForkSession),
        "/rename" => SlashParseResult::Local(LocalCommand::RenameSession(rest.join(" "))),
        "/recap" => SlashParseResult::Local(LocalCommand::RecapSession),
        "/export" => SlashParseResult::Local(LocalCommand::ExportSession(
            rest.first().map(|s| (*s).to_string()),
        )),
        "/memory" | "/memories" => SlashParseResult::Local(LocalCommand::MemoryAction(
            rest.iter().map(|s| (*s).to_string()).collect(),
        )),
        "/workflow" | "/workflows" => SlashParseResult::Local(LocalCommand::WorkflowsList),
        "/powers" | "/power" => SlashParseResult::Local(LocalCommand::PowersCli(
            rest.iter().map(|s| (*s).to_string()).collect(),
        )),
        "/settings" | "/setting" => SlashParseResult::Local(LocalCommand::SettingsCli(
            rest.iter().map(|s| (*s).to_string()).collect(),
        )),
        "/whoami" => SlashParseResult::Local(LocalCommand::KiroCliInfo(vec!["whoami".into()])),
        "/profile" => SlashParseResult::Local(LocalCommand::KiroCliInfo(vec!["profile".into()])),
        "/doctor" | "/diagnostic" => {
            SlashParseResult::Local(LocalCommand::KiroCliInfo(vec!["diagnostic".into()]))
        }
        "/update" => SlashParseResult::Local(LocalCommand::KiroCliUpdate(
            rest.iter().map(|s| (*s).to_string()).collect(),
        )),
        "/cli" | "/kiro" => {
            if rest.is_empty() {
                SlashParseResult::Local(LocalCommand::KiroCliInfo(vec!["--help".into()]))
            } else {
                SlashParseResult::Local(LocalCommand::KiroCliInfo(
                    rest.iter().map(|s| (*s).to_string()).collect(),
                ))
            }
        }
        "/refresh-cli" | "/sync-cli" => {
            SlashParseResult::Local(LocalCommand::RefreshCliCapabilities)
        }
        "/width" | "/resize" => {
            if rest.len() >= 2
                && let Ok(cols) = rest[1].parse::<u16>()
            {
                SlashParseResult::Local(LocalCommand::ResizePane {
                    target: rest[0].to_lowercase(),
                    cols,
                })
            } else {
                SlashParseResult::Local(LocalCommand::ShowHelp)
            }
        }
        "/skills" | "/skill" | "/steering" => SlashParseResult::Local(LocalCommand::OpenSkills),
        "/credits" | "/usage" | "/cost" | "/hooks" => {
            SlashParseResult::Local(LocalCommand::OpenCredits)
        }
        "/logs" | "/log" | "/debug" => SlashParseResult::Local(LocalCommand::OpenLogs),
        "/git" | "/diff" => {
            if let Some(base) = rest.first() {
                SlashParseResult::Local(LocalCommand::WorktreeDiff {
                    base: Some((*base).to_string()),
                })
            } else {
                SlashParseResult::Local(LocalCommand::ViewGit)
            }
        }
        "/project" | "/projects" | "/proj" => match rest {
            ["add", path, name @ ..] => {
                let n = if name.is_empty() {
                    None
                } else {
                    Some(name.join(" "))
                };
                SlashParseResult::Local(LocalCommand::ProjectAdd {
                    path: Some((*path).to_string()),
                    name: n,
                })
            }
            ["add"] | [] => SlashParseResult::Local(LocalCommand::ProjectAdd {
                path: None,
                name: None,
            }),
            ["rename", name @ ..] => {
                SlashParseResult::Local(LocalCommand::ProjectRename(name.join(" ")))
            }
            ["rm" | "remove" | "del"] => SlashParseResult::Local(LocalCommand::ProjectRemove),
            _ => SlashParseResult::Local(LocalCommand::ProjectAdd {
                path: None,
                name: None,
            }),
        },
        "/env" | "/envs" | "/branch" => match rest {
            [] | ["new"] => SlashParseResult::Local(LocalCommand::EnvNew {
                name: None,
                is_worktree: if head == "/branch" { Some(false) } else { None },
            }),
            ["rename", name @ ..] => {
                SlashParseResult::Local(LocalCommand::EnvRename(name.join(" ")))
            }
            ["rm" | "remove" | "del", flags @ ..] => SlashParseResult::Local(
                LocalCommand::EnvRemove {
                    force: flags.contains(&"--force") || flags.contains(&"-f"),
                },
            ),
            args => {
                let mut is_wt = if head == "/branch" { Some(false) } else { None };
                let mut parts = Vec::new();
                for &tok in args {
                    match tok {
                        "new" | "add" => {}
                        "--wt" | "--worktree" => is_wt = Some(true),
                        "--br" | "--branch" => is_wt = Some(false),
                        other => parts.push(other),
                    }
                }
                SlashParseResult::Local(LocalCommand::EnvNew {
                    name: (!parts.is_empty()).then(|| parts.join(" ")),
                    is_worktree: is_wt,
                })
            }
        },
        "/save" => SlashParseResult::Local(LocalCommand::SaveWorkspaceState),
        "/term" | "/terminal" | "/sh" => match rest {
            ["new" | "add" | "+", title @ ..] => SlashParseResult::Local(
                LocalCommand::NewTermTab((!title.is_empty()).then(|| title.join(" "))),
            ),
            ["rename", title @ ..] => {
                SlashParseResult::Local(LocalCommand::RenameTermTab(title.join(" ")))
            }
            ["close" | "rm" | "x", ..] => SlashParseResult::Local(LocalCommand::CloseTermTab),
            _ => SlashParseResult::Local(LocalCommand::ViewTerm),
        },
        "/chat" => match rest {
            ["new" | "add" | "+", title @ ..] => SlashParseResult::Local(
                LocalCommand::NewChatTab((!title.is_empty()).then(|| title.join(" "))),
            ),
            ["rename", title @ ..] => {
                SlashParseResult::Local(LocalCommand::RenameChatTab(title.join(" ")))
            }
            ["close" | "rm" | "x", ..] => SlashParseResult::Local(LocalCommand::CloseChatTab),
            _ => SlashParseResult::Local(LocalCommand::ViewChat),
        },
        "/restart" => SlashParseResult::Local(LocalCommand::RestartSession),
        "/stop" => SlashParseResult::Local(LocalCommand::StopSession),
        "/resume" | "/sessions" => SlashParseResult::Local(LocalCommand::ResumeSession(
            rest.first().map(|s| (*s).to_string()),
        )),
        "/compact" => SlashParseResult::Local(LocalCommand::CompactSession),
        "/clear" => SlashParseResult::Local(LocalCommand::ClearChat),
        "/help" | "/?" => SlashParseResult::Local(LocalCommand::ShowHelp),
        _ => SlashParseResult::ForwardToAcp(trimmed.to_string()),
    }
}

fn parse_mcp_args(rest: &[&str]) -> LocalCommand {
    match rest {
        [] => LocalCommand::McpOpen,
        ["tools"] => LocalCommand::McpTools(None),
        ["tools", srv, ..] => LocalCommand::McpTools(Some((*srv).to_string())),
        ["toggle", srv, ..] => LocalCommand::McpToggle((*srv).to_string()),
        ["list" | "ls" | "add" | "remove" | "rm" | "status" | "import" | "idp", ..] => {
            let mut args: Vec<String> = rest.iter().map(|s| (*s).to_string()).collect();
            if args[0] == "ls" {
                args[0] = "list".to_string();
            } else if args[0] == "rm" {
                args[0] = "remove".to_string();
            }
            if args[0] == "status" && args.len() == 2 && !args[1].starts_with('-') {
                let name = args[1].clone();
                args = vec!["status".to_string(), "--name".to_string(), name];
            }
            LocalCommand::McpCliSubcommand(args)
        }
        [srv] => LocalCommand::McpTools(Some((*srv).to_string())),
        _ => LocalCommand::McpOpen,
    }
}

fn parse_worktree_args(args: &[&str]) -> LocalCommand {
    if args.is_empty() {
        return LocalCommand::WorktreeOpenModal;
    }

    match args[0] {
        "list" | "ls" => LocalCommand::WorktreeList,
        "term" | "sh" => LocalCommand::WorktreeTerm,
        "diff" => LocalCommand::WorktreeDiff {
            base: args.get(1).map(|s| (*s).to_string()),
        },
        "switch" | "sw" | "checkout" | "co" => {
            if let Some(q) = args.get(1) {
                LocalCommand::WorktreeSwitch {
                    query: (*q).to_string(),
                }
            } else {
                LocalCommand::WorktreeOpenModal
            }
        }
        "rm" | "remove" | "del" | "delete" => {
            let mut force = false;
            let mut target = None;
            for tok in &args[1..] {
                if *tok == "--force" || *tok == "-f" {
                    force = true;
                } else if target.is_none() {
                    target = Some((*tok).to_string());
                }
            }
            LocalCommand::WorktreeRemove { target, force }
        }
        "new" | "add" | "create" => {
            if args.len() < 2 {
                LocalCommand::WorktreeOpenModal
            } else {
                parse_create_flags(&args[1..])
            }
        }
        _ => parse_create_flags(args),
    }
}

fn parse_create_flags(args: &[&str]) -> LocalCommand {
    let mut name = String::new();
    let mut from_base = None;
    let mut open_term = false;
    let mut carry_context = false;

    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--from" | "--base" | "-b" => {
                if let Some(val) = args.get(i + 1) {
                    from_base = Some((*val).to_string());
                    i += 2;
                    continue;
                }
            }
            "--term" | "--sh" | "-t" => {
                open_term = true;
            }
            "--carry" | "--handoff" | "-c" => {
                carry_context = true;
            }
            other if !other.starts_with('-') && name.is_empty() => {
                name = other.to_string();
            }
            _ => {}
        }
        i += 1;
    }

    if name.is_empty() {
        LocalCommand::WorktreeOpenModal
    } else {
        LocalCommand::WorktreeCreateOrSwitch {
            name,
            from_base,
            open_term,
            carry_context,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_worktree_create_with_flags() {
        let res = parse_slash_command("/worktree feat/promo --from develop --term --carry");
        assert_eq!(
            res,
            SlashParseResult::Local(LocalCommand::WorktreeCreateOrSwitch {
                name: "feat/promo".to_string(),
                from_base: Some("develop".to_string()),
                open_term: true,
                carry_context: true,
            })
        );
    }

    #[test]
    fn parses_wt_rm_force_and_forwards_unknown() {
        assert_eq!(
            parse_slash_command("/wt rm feat/promo --force"),
            SlashParseResult::Local(LocalCommand::WorktreeRemove {
                target: Some("feat/promo".to_string()),
                force: true,
            })
        );
        assert_eq!(
            parse_slash_command("/custom-skill arg1"),
            SlashParseResult::ForwardToAcp("/custom-skill arg1".to_string())
        );
    }

    #[test]
    fn parses_mcp_tools_and_kiro_cli_commands() {
        assert_eq!(
            parse_slash_command("/mcp tools postgres"),
            SlashParseResult::Local(LocalCommand::McpTools(Some("postgres".to_string())))
        );
        assert_eq!(
            parse_slash_command("/mcp status fetch"),
            SlashParseResult::Local(LocalCommand::McpCliSubcommand(vec![
                "status".into(),
                "--name".into(),
                "fetch".into()
            ]))
        );
        assert_eq!(
            parse_slash_command("/autopilot off"),
            SlashParseResult::Local(LocalCommand::ToggleAutopilot(Some(false)))
        );
    }
}
