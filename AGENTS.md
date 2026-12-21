# AGENTS.md — Engineering Guide for AI Coding Agents

This file is the canonical technical reference for AI coding agents working on **`kiro-code`**. Read this before making edits. For deep system diagrams, see [`ARCHITECTURE.md`](./ARCHITECTURE.md). For domain-specific workflows, load the project skills in [`.agents/skills/`](./.agents/skills/).

## Project Overview

`kiro-code` is a **Rust (Edition 2024, MSRV 1.85)** terminal UI (`ratatui` + `crossterm` + `tokio`) built on top of **`kiro-cli acp`** (`v3` and legacy `v2`). It provides:
- Multi-project & multi-worktree (plus auto-stashing `Branch`-mode) workspace management.
- Concurrent background ACP sessions with multiple chat tabs per environment.
- Integrated Git view (Changes, Branches, Commits, unified diffs, staging, committing).
- Embedded live PTY terminal tabs (`portable-pty` + `vt100`) per environment.
- Right Inspector sidebar for Agents, Skills, MCP servers/tools (`mcp.json` atomic editing), Hooks/Credits, and Logs.

## Essential Commands

```bash
# Fast compile check
cargo check

# Run full unit test suite
cargo test

# Run a single test by substring
cargo test parses_nested_untracked

# Linting & formatting
cargo fmt --check
cargo clippy --all-targets

# Release build
cargo build --release

# Non-interactive environment discovery smoke test (prints JSON and exits)
cargo run -- --check-env .
```

Always run `cargo test` and `cargo clippy --all-targets` before finishing a task.

## Repository Map

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | CLI parsing (`clap`), terminal raw-mode/alt-screen lifecycle, main `tokio::select!` event loop, clipboard & panic hook |
| `src/app.rs` | Central `App` state, `FocusArea`, `CenterTab`, `ModalState`, `LayoutHitMap`, keyboard & mouse routing, `BgEvent` dispatch, `InputEditor` |
| `src/config.rs` | `~/.config/kiro-code/config.toml` and repo-local `.kiro-code.toml` loading, `EnginePreference` (`v3`/`v2`), worktree path & hook templates |
| `src/commands.rs` | Slash command parser (`parse_slash_command`), `LocalCommand`, `BUILTIN_SLASH_SUGGESTIONS` |
| `src/acp/` | `kiro-cli acp` JSON-RPC protocol: `transport.rs` (child process + NDJSON I/O), `client.rs` (handshake, session lifecycle), `mapper.rs` (notifications → `SessionEvent`) |
| `src/session/` | Per-environment session actors (`actor.rs`), multi-tab manager (`manager.rs`), transcript/tool/permission state (`state.rs`) |
| `src/ui/` | Pure Ratatui rendering: `mod.rs` (layout), `top_bar.rs`, `sidebar.rs`, `chat.rs`, `git_view.rs`, `term_view.rs`, `inspector.rs`, `modals.rs`, `theme.rs`, `wrap.rs` |
| `src/worktree/` | Git operations: `git.rs` (worktrees, porcelain v2 status, branches, commits, stash switching), `diff.rs` (file/branch/commit/inline diffs), `hooks.rs` (CoW dep cloning, symlinks & post-create commands) |
| `src/terminal/` | Embedded PTY tabs (`pty.rs` via `portable-pty` + `vt100`), clipboard/bell/external shell (`mod.rs`) |
| `src/kiro_fs/` | Kiro workspace discovery: `scanner.rs` (`.kiro` & `~/.kiro`), `mcp.rs` (atomic `mcp.json` mutations), `cli_discovery.rs` (`kiro-cli --help` capabilities), `watcher.rs` (`notify`) |
| `src/workspace/` | Persistent multi-project manifest (`~/.local/share/kiro-code/state.json`), local repo discovery, branch slugification |
| `src/telemetry/` | Usage/credits persistence per repository |

## Critical Invariants (Do Not Break)

1. **Never block the UI event loop:**
   - All `git`, `kiro-cli`, and filesystem scans MUST run inside `tokio::task::spawn_blocking` and send results back over `self.bg_tx` (`BgEvent`).
   - Startup uses `list_worktrees_fast()` (<5ms) and defers `git status` and catalog scans to background tasks.
2. **Input & Shortcut Precedence (`App::handle_key` in `src/app.rs`):**
   - Exact order:
     1. `Alt+M` (toggle mouse capture)
     2. Active modal (`if self.modal.is_some()`)
     3. Universal view-switching shortcuts (`handle_center_tab_shortcut`: `Ctrl+G`, `Ctrl+T`, `Ctrl+]`, `Ctrl+\`, `Ctrl+Tab`/`BackTab`, `Ctrl+PgUp`/`PgDn`, `Alt+1/2/3`, `Ctrl+1/2/3`)
     4. Live PTY forwarding (`FocusArea::TermPane && CenterTab::Term`)
     5. Global shortcuts (`Ctrl+Q`, `F1`, `Ctrl+P`, `Ctrl+K`, `Ctrl+O`, `Ctrl+B`, `Ctrl+I`, `Ctrl+W`, `Ctrl+R`, `Alt+Y/A/N`, `Alt+[/]/+/-`)
     6. Pending permission card direct resolution
     7. `FocusArea::Input` (`handle_input_key`)
     8. Navigation mode (`handle_sidebar_key`, `handle_chat_stream_key`, `handle_git_key`, `handle_inspector_key`)
   - **macOS rule:** Never rely exclusively on `Alt+<key>` for primary workflows — macOS Option often sends Unicode symbols. Always provide a standard ASCII `Ctrl+` shortcut.
3. **Mouse Hit-Testing (`LayoutHitMap`):**
   - `app.hit_map.clear()` is called at the start of every `render_app()` frame.
   - Every clickable tab/button or resizable divider MUST record its `Rect` during render and match it in `App::handle_mouse`.
4. **Git Nested Paths & Non-ASCII Filenames:**
   - Always pass `-c core.quotepath=false` and `--untracked-files=all` when running `git status --porcelain=v2`.
   - `parse_status_porcelain_v2` must handle `1 ` (9 fields), `2 ` (10 fields), `u ` (11 fields), and `? ` (untracked), plus unquoting.
   - `load_working_file_diff` must handle directories gracefully (e.g., nested `.git` repositories).
5. **Atomic File Mutations:**
   - Editing `mcp.json` (`src/kiro_fs/mcp.rs`) or `state.json` (`src/workspace/mod.rs`) MUST preserve unknown keys (`serde_json` `preserve_order`) and write atomically (write temp file in same directory + rename).
6. **Clean Process Shutdown:**
   - Never leak `kiro-cli acp` child processes or PTY shells when quitting (`Ctrl+Q`) or removing worktrees (`/wt rm`).

## Common Extension Recipes

### Adding a New Slash Command
1. Add a variant to `LocalCommand` and an entry to `BUILTIN_SLASH_SUGGESTIONS` in `src/commands.rs`.
2. Parse it in `parse_slash_command()` and add a unit test in `src/commands.rs`.
3. Handle it in `App::execute_local_command()` in `src/app.rs`.
4. Document it in `src/ui/modals.rs` (`ModalState::Help`) and `README.md`.

### Adding a New Background Task
1. Add a variant to `BgEvent` in `src/app.rs`.
2. Spawn work with `tokio::task::spawn_blocking` cloning `self.bg_tx`.
3. Handle the variant in `App::handle_bg_event()` (guard stale responses with worktree path or monotonic `req_seq`).

### Adding a New Keybinding
1. Verify no collision in `App::handle_key()` and `App::handle_input_key()` (and consider PTY behavior if global).
2. Update relevant UI hints (`top_bar.rs`, `git_view.rs`, `term_view.rs`) and `ModalState::Help` in `src/ui/modals.rs`.

## Project-Local Skills

Load these skills from `.agents/skills/` when working in their respective areas:
- `.agents/skills/tui-development/SKILL.md` — Ratatui panes, `LayoutHitMap`, themes, focus & keybindings
- `.agents/skills/acp-protocol/SKILL.md` — `kiro-cli acp` v3/v2 JSON-RPC transport, event mapping, session actors
- `.agents/skills/git-worktree-ops/SKILL.md` — Git status/diff, worktree/branch environments, post-create hooks
- `.agents/skills/release-and-qa/SKILL.md` — Pre-commit/release verification, clippy, formatting, changelog
