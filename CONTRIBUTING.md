# Contributing to `kiro-code`

Thank you for your interest in contributing to `kiro-code`! Whether you are a human developer or an AI coding agent, this guide explains how to set up the project, follow its conventions, and submit high-quality pull requests.

> **AI Agents:** Please read [`AGENTS.md`](./AGENTS.md), [`ARCHITECTURE.md`](./ARCHITECTURE.md), and the project skills in [`.agents/skills/`](./.agents/skills/) before making changes.

## Prerequisites

- **Rust** `1.85+` (Edition 2024) — install via [rustup](https://rustup.rs/)
- **Git** `2.30+` (for `git worktree` and `git status --porcelain=v2`)
- **`kiro-cli`** installed on `PATH` (optional for unit tests, required for live ACP sessions)

## Local Development

```bash
# Clone and build
git clone <repository-url>
cd kiro-code

# Fast type-check
cargo check

# Run unit tests
cargo test

# Run linter & formatting checks
cargo fmt --check
cargo clippy --all-targets

# Run against any local git repository
cargo run -- /path/to/your-repo

# Verify environment discovery without entering the TUI
cargo run -- --check-env /path/to/your-repo
```

## Coding Guidelines

1. **Keep the UI thread non-blocking:** Never run `git`, `kiro-cli`, or directory scans synchronously inside `handle_key`, `handle_mouse`, or `render_*`. Spawn them via `tokio::task::spawn_blocking` and deliver results through `BgEvent`.
2. **Preserve macOS & cross-terminal ergonomics:** Avoid binding primary workflows solely to `Alt+<key>` (Option on macOS often emits non-ASCII characters). Prefer `Ctrl+` combinations that work across Terminal.app, iTerm2, Ghostty, Kitty, WezTerm, Alacritty, and tmux.
3. **Update `LayoutHitMap` alongside rendering:** Any new clickable tab, button, or resizable border must register its `Rect` in `LayoutHitMap` during rendering and handle it in `handle_mouse`.
4. **Atomic file persistence:** When writing user config or state files (`state.json`, `mcp.json`), preserve unknown JSON keys and write via temp file + rename.
5. **Write focused unit tests:** Parsing logic (ACP payloads, git porcelain output, slash commands, line wrapping, config/state persistence) should always include unit tests.

## Pull Request Checklist

- [ ] `cargo fmt --check` passes
- [ ] `cargo clippy --all-targets` passes cleanly
- [ ] `cargo test` passes
- [ ] New shortcuts or commands are reflected in the Help modal (`src/ui/modals.rs`) and `README.md`
- [ ] `CHANGELOG.md` updated under `[Unreleased]` for user-visible changes
- [ ] No personal paths, secrets, or local repository names committed

## Commit Messages

Use clear, concise imperative commit subjects (Conventional Commits style recommended):

- `feat(git): show nested untracked files in diff viewer`
- `fix(term): route Ctrl+G directly to Git view`
- `docs: add AGENTS.md and architecture overview`
- `refactor(ui): extract top bar tab badge rendering`
