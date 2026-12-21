mod acp;
mod app;
mod commands;
mod config;
mod kiro_fs;
mod session;
mod telemetry;
mod terminal;
mod ui;
mod workspace;
mod worktree;

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, ValueEnum};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    EventStream, KeyEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures::StreamExt;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use serde_json::json;
use tokio::sync::mpsc;

use crate::app::{App, BgEvent};
use crate::config::{AppConfig, EnginePreference};
use crate::kiro_fs::scanner::KiroCatalog;
use crate::session::actor::RoutedSessionEvent;
use crate::terminal::{copy_to_clipboard, suspend_tui_for_shell};
use crate::ui::render_app;
use crate::worktree::git::{discover_repo_roots, list_worktrees};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliEngine {
    V3,
    V2,
}

#[derive(Debug, Parser)]
#[command(
    name = "kiro-code",
    version,
    about = "Multi-worktree Rust TUI over kiro-cli acp"
)]
struct Cli {
    /// Target repository or worktree directory (defaults to current working directory).
    #[arg(value_name = "PATH")]
    path: Option<PathBuf>,

    /// Override ACP agent engine ("v3" or "v2").
    #[arg(long, value_enum)]
    engine: Option<CliEngine>,

    /// Initial agent / mode to launch with (mirrors `kiro-cli --agent`).
    #[arg(long)]
    agent: Option<String>,

    /// Initial model ID to use (mirrors `kiro-cli chat --model`).
    #[arg(long)]
    model: Option<String>,

    /// Initial thinking effort level (mirrors `kiro-cli chat --effort`).
    #[arg(long)]
    effort: Option<String>,

    /// Auto-approve all tool permission requests (mirrors `kiro-cli chat -a`).
    #[arg(short = 'a', long = "trust-all-tools")]
    trust_all_tools: bool,

    /// Comma-separated trusted tool patterns (mirrors `kiro-cli chat --trust-tools`).
    #[arg(long = "trust-tools")]
    trust_tools: Option<String>,

    /// Open resume session picker on launch (mirrors `kiro-cli -r`).
    #[arg(short = 'r', long)]
    resume: bool,

    /// Resume a specific session ID on launch (mirrors `kiro-cli --resume-id`).
    #[arg(long = "resume-id")]
    resume_id: Option<String>,

    /// Custom path to config.toml.
    #[arg(long)]
    config: Option<PathBuf>,

    /// Print discovered worktrees, Kiro catalog (.kiro + ~/.kiro), and config as JSON and exit.
    #[arg(long)]
    check_env: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let start_dir = match &cli.path {
        Some(p) => p.clone(),
        None => std::env::current_dir()?,
    };

    let mut cfg = AppConfig::load(cli.config.as_deref())?;
    if let Some(eng) = cli.engine {
        cfg.engine = match eng {
            CliEngine::V3 => EnginePreference::V3,
            CliEngine::V2 => EnginePreference::V2,
        };
    }
    if cli.trust_all_tools {
        cfg.trust_all_tools = true;
    }
    if let Some(tt) = cli.trust_tools {
        cfg.trust_tools = Some(tt);
    }

    init_file_logging();

    if cli.check_env {
        let (main_root, current_wt) = discover_repo_roots(&start_dir)?;
        let worktrees = list_worktrees(&main_root)?;
        let catalog = KiroCatalog::scan(&current_wt);
        let report = json!({
            "mainRepoRoot": main_root,
            "activeWorktree": current_wt,
            "engine": cfg.engine.as_cli_str(),
            "worktreeTemplate": cfg.worktree_template,
            "worktrees": worktrees.iter().map(|w| json!({
                "path": w.path,
                "branch": w.branch,
                "isMain": w.is_main,
                "dirtyBadge": w.summary.compact_badge(),
            })).collect::<Vec<_>>(),
            "catalog": {
                "agents": catalog.agents.len(),
                "skills": catalog.skills.len(),
                "steering": catalog.steering.len(),
                "hooks": catalog.hooks.len(),
                "mcpServers": catalog.mcp_servers.iter().map(|m| json!({
                    "name": m.name,
                    "scope": m.scope.label(),
                    "disabled": m.disabled,
                    "transport": m.transport_summary,
                })).collect::<Vec<_>>(),
            }
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    install_panic_hook();

    let (session_ev_tx, mut session_ev_rx) = mpsc::unbounded_channel::<RoutedSessionEvent>();
    let (pty_dirty_tx, mut pty_dirty_rx) = mpsc::unbounded_channel::<()>();
    let (fs_dirty_tx, mut fs_dirty_rx) = mpsc::unbounded_channel::<()>();
    let (bg_tx, mut bg_rx) = mpsc::unbounded_channel::<BgEvent>();

    let mut app = App::new(
        &start_dir,
        cfg,
        session_ev_tx,
        pty_dirty_tx,
        fs_dirty_tx,
        bg_tx,
    )?;

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableBracketedPaste,
        EnableMouseCapture
    )?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;
    if let Ok(sz) = terminal.size() {
        app.last_term_width = sz.width;
    }

    if let Some(agent) = cli.agent {
        app.execute_local_command(crate::commands::LocalCommand::SwitchAgent(Some(agent)));
    }
    if let Some(model) = cli.model {
        app.execute_local_command(crate::commands::LocalCommand::SwitchModel(Some(model)));
    }
    if let Some(eff) = cli.effort {
        app.execute_local_command(crate::commands::LocalCommand::SwitchEffort(Some(eff)));
    }
    if let Some(sid) = cli.resume_id {
        app.execute_local_command(crate::commands::LocalCommand::ResumeSession(Some(sid)));
    } else if cli.resume {
        app.execute_local_command(crate::commands::LocalCommand::ResumeSession(None));
    }

    let mut term_events = EventStream::new();
    // Lightweight 120ms spinner tick — zero CPU when sessions are idle!
    let mut spinner_interval = tokio::time::interval(Duration::from_millis(120));
    // Non-blocking background git status refresh every 20s
    let mut git_poll_interval = tokio::time::interval(Duration::from_secs(20));
    // Re-check installed kiro-cli version/commands every 5 minutes (cached by version + binary fingerprint)
    let mut cli_poll_interval = tokio::time::interval(Duration::from_secs(300));
    cli_poll_interval.tick().await;
    let mut needs_redraw = true;
    let mut last_mouse_capture = app.mouse_capture_enabled;

    loop {
        if app.mouse_capture_enabled != last_mouse_capture {
            if app.mouse_capture_enabled {
                let _ = execute!(terminal.backend_mut(), EnableMouseCapture);
            } else {
                let _ = execute!(terminal.backend_mut(), DisableMouseCapture);
            }
            last_mouse_capture = app.mouse_capture_enabled;
        }

        if needs_redraw {
            terminal.draw(|f| render_app(f, &mut app))?;
            needs_redraw = false;
            if let Some(text) = app.pending_copy_text.take() {
                let _ = copy_to_clipboard(&text);
                let line_count = text.lines().count();
                let char_count = text.chars().count();
                let msg = if line_count > 1 {
                    format!("Copied {line_count} lines ({char_count} chars) to clipboard")
                } else {
                    format!("Copied {char_count} chars to clipboard")
                };
                app.set_toast(msg, false);
                needs_redraw = true;
            }
        }

        if let Some(shell_cwd) = app.pending_suspend_shell.take() {
            let _ = execute!(
                terminal.backend_mut(),
                DisableBracketedPaste,
                DisableMouseCapture
            );
            let _ = suspend_tui_for_shell(&shell_cwd);
            let _ = execute!(terminal.backend_mut(), EnableBracketedPaste);
            if app.mouse_capture_enabled {
                let _ = execute!(terminal.backend_mut(), EnableMouseCapture);
            }
            terminal.clear()?;
            app.spawn_worktrees_refresh();
            app.on_fs_changed();
            app.spawn_cli_discovery(false);
            needs_redraw = true;
            continue;
        }

        if app.should_quit {
            break;
        }

        tokio::select! {
            biased;

            Some(Ok(ev)) = term_events.next() => {
                match ev {
                    Event::Key(key) if key.kind == KeyEventKind::Press => {
                        app.handle_key(key);
                        needs_redraw = true;
                    }
                    Event::Mouse(mouse) => {
                        if app.handle_mouse(mouse) {
                            needs_redraw = true;
                        }
                    }
                    Event::Paste(text) => {
                        app.handle_paste(text);
                        needs_redraw = true;
                    }
                    Event::Resize(w, _) => {
                        app.last_term_width = w;
                        needs_redraw = true;
                    }
                    _ => {}
                }
            }
            Some(routed) = session_ev_rx.recv() => {
                app.handle_routed_session_event(routed);
                while let Ok(more) = session_ev_rx.try_recv() {
                    app.handle_routed_session_event(more);
                }
                needs_redraw = true;
            }
            Some(bg_ev) = bg_rx.recv() => {
                app.handle_bg_event(bg_ev);
                while let Ok(more) = bg_rx.try_recv() {
                    app.handle_bg_event(more);
                }
                needs_redraw = true;
            }
            Some(()) = pty_dirty_rx.recv() => {
                while pty_dirty_rx.try_recv().is_ok() {}
                needs_redraw = true;
            }
            Some(()) = fs_dirty_rx.recv() => {
                while fs_dirty_rx.try_recv().is_ok() {}
                app.on_fs_changed();
            }
            _ = spinner_interval.tick() => {
                let (running, _, _, _) = app.sessions.status_counts();
                if running > 0 {
                    app.tick_count = app.tick_count.wrapping_add(1);
                    needs_redraw = true;
                }
            }
            _ = git_poll_interval.tick() => {
                app.spawn_worktrees_refresh();
            }
            _ = cli_poll_interval.tick() => {
                app.spawn_cli_discovery(false);
            }
        }
    }

    app.shutdown();
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        DisableBracketedPaste,
        DisableMouseCapture,
        LeaveAlternateScreen
    )?;
    terminal.show_cursor()?;
    Ok(())
}

fn init_file_logging() {
    let log_dir = AppConfig::data_dir().join("logs");
    if std::fs::create_dir_all(&log_dir).is_ok() {
        let file_appender = tracing_appender::rolling::daily(log_dir, "kiro-code.log");
        let _ = tracing_subscriber::fmt()
            .with_writer(file_appender)
            .with_ansi(false)
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
            )
            .try_init();
    }
}

fn install_panic_hook() {
    let orig = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic_info| {
        let _ = disable_raw_mode();
        let _ = execute!(
            io::stdout(),
            DisableBracketedPaste,
            DisableMouseCapture,
            LeaveAlternateScreen
        );
        orig(panic_info);
    }));
}
