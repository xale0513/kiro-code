# Changelog

All notable changes to `kiro-code` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.1] - 2026-12-22

### Added
- Right-click context menus across the sidebar (Projects & Environments), Project Picker (`Ctrl+P`), and Chat/Term tabs — including **Remove from list (keep files)** for projects.
- Unified center pane mode bar (`Chat ^] | Git (N) ^G | Term ^T │ project / env [wt]`) placed directly above view tabs so switching always stays scoped to the active project and worktree.

### Changed
- Simplified top bar keybinding hints (`^G Git · ^T Term · ^] Chat · ^P Projects · ^K Worktrees · F1 Help`).
- Updated `README.md` with installation instructions for GitHub Releases, Cargo, and mouse/context menu docs.

## [0.1.0] - 2026-12-21
- Project removal from the workspace list via `Ctrl+D` / `Del` in Project Picker (`Ctrl+P`), `d` / `Del` on a project header in the sidebar (with confirmation modal; repository files on disk are never deleted), or `/project rm`.
- Fast Copy-on-Write (CoW / reflink) cloning for worktree dependencies (`auto_clone_deps = true` for `node_modules`, `vendor`, `Pods` plus `post_create_copies`) and per-repository `.kiro-code.toml` hook overrides.
- Universal, macOS-friendly view-switching shortcuts that work across Chat Input, Git, and live PTY Terminal (`Ctrl+G` toggle Git, `Ctrl+T` toggle Term, `Ctrl+]` return to Chat, `Ctrl+\` / `Ctrl+Tab` cycle views, `Alt+1/2/3` and `Ctrl+1/2/3` direct jump).
- Top bar shortcut badges (`Chat ^]`, `Git ^G`, `Term ^T`) and live dirty-file count badge on the Git tab.
- `i` (return to Chat) and `t` (jump to Term) quick keys inside Git view, plus cursor preservation on Git status refresh.
- Open-source documentation, agent instructions (`AGENTS.md`, `CLAUDE.md`, `ARCHITECTURE.md`), project-local agent skills (`.agents/skills/`), and GitHub CI/templates.

### Fixed
- Nested untracked files now appear individually in Git Changes and render full diffs (`--untracked-files=all`, `-c core.quotepath=false`, unmerged `u ` porcelain v2 parsing, and graceful preview for nested git repos / directories).
- `Ctrl+G` inside the live PTY terminal now switches directly to Git instead of Chat.

## [0.1.0] - 2026-12-17

### Added
- Multi-project and multi-worktree Rust TUI workspace over `kiro-cli acp` (`v3` and legacy `v2`).
- Concurrent background ACP sessions per environment with multiple chat tabs.
- Integrated Git view (Changes, Branches, Commits, staging, committing, branch diff comparison).
- Embedded live PTY terminal tabs per environment with mouse support and scrollback.
- Inspector sidebar for Agents, Skills, MCP servers/tools (with atomic `mcp.json` toggles), Hooks/Credits, and Logs.
- Interactive `/` command palette, `@file` fuzzy mentions, inline permission cards, mouse resizing, and drag-to-copy.
