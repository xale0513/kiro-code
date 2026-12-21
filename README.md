# kiro-code

A fast, multi-project, multi-worktree Rust TUI workspace over **`kiro-cli acp`** — combining concurrent AI coding sessions, an integrated Git diff/branch/commit viewer, and embedded live PTY terminals in one keyboard- and mouse-friendly terminal interface.

Built with Rust, [`ratatui`](https://ratatui.rs/), [`tokio`](https://tokio.rs/), and [`portable-pty`](https://docs.rs/portable-pty/).

## Features

- **Multi-Project & Multi-Worktree Workspace** — Manage multiple repositories and isolated `git worktree` (or auto-stashing `Branch`) environments side by side. Background ACP sessions and PTYs keep running while you switch.
- **Native `kiro-cli acp` Integration (`v3` & `v2`)** — Streaming thoughts, tool calls with inline diffs, interactive permission cards, slash commands, `@file` fuzzy mentions, reasoning effort & model pickers, and session resume/fork.
- **Integrated Git View** — Inspect staged, modified, and nested untracked files with unified diffs, stage/unstage (`s` / `S`), commit (`m`), switch/checkout branches, inspect commit history, and compare `base...HEAD` (`B`).
- **Embedded Live PTY Terminals** — Multiple persistent shell tabs per environment with full mouse forwarding (e.g. `nvim`), drag-to-copy, and scrollback (`Shift+PgUp/PgDn`).
- **Inspector Sidebar** — Browse and manage Agents, Skills, MCP servers & per-tool `disabledTools`/`autoApprove` toggles (atomic edits to `mcp.json`), Hooks/Credits telemetry, and Logs.
- **Fluid Keyboard + Mouse UX** — Universal `Ctrl+` shortcuts that work cleanly on macOS and Linux, plus mouse clicking, wheel scrolling, pane divider dragging, and drag-to-copy.

## Prerequisites

- **Rust `1.85+`** (Edition 2024)
- **Git `2.30+`**
- **`kiro-cli`** installed and available on `PATH`

## Installation

### Prebuilt Binaries (GitHub Releases)

No Rust toolchain required. Download the latest archive for your platform from [GitHub Releases](https://github.com/Sasha-Zayets/kiro-code/releases/latest):

```bash
# macOS (Apple Silicon)
curl -fL https://github.com/Sasha-Zayets/kiro-code/releases/latest/download/kiro-code-v0.1.1-aarch64-apple-darwin.tar.gz | tar -xz
sudo mv kiro-code-v0.1.1-aarch64-apple-darwin/kiro-code /usr/local/bin/
rm -rf kiro-code-v0.1.1-aarch64-apple-darwin

# macOS (Intel)
curl -fL https://github.com/Sasha-Zayets/kiro-code/releases/latest/download/kiro-code-v0.1.1-x86_64-apple-darwin.tar.gz | tar -xz
sudo mv kiro-code-v0.1.1-x86_64-apple-darwin/kiro-code /usr/local/bin/
rm -rf kiro-code-v0.1.1-x86_64-apple-darwin

# Linux (x86_64)
curl -fL https://github.com/Sasha-Zayets/kiro-code/releases/latest/download/kiro-code-v0.1.1-x86_64-unknown-linux-gnu.tar.gz | tar -xz
sudo mv kiro-code-v0.1.1-x86_64-unknown-linux-gnu/kiro-code /usr/local/bin/
rm -rf kiro-code-v0.1.1-x86_64-unknown-linux-gnu

# Linux (ARM64)
curl -fL https://github.com/Sasha-Zayets/kiro-code/releases/latest/download/kiro-code-v0.1.1-aarch64-unknown-linux-gnu.tar.gz | tar -xz
sudo mv kiro-code-v0.1.1-aarch64-unknown-linux-gnu/kiro-code /usr/local/bin/
rm -rf kiro-code-v0.1.1-aarch64-unknown-linux-gnu
```

*(SHA-256 checksums `.sha256` are attached to every release.)*

### Install via Cargo

```bash
# Install directly from GitHub
cargo install --git https://github.com/Sasha-Zayets/kiro-code

# Update to the latest version
cargo install --git https://github.com/Sasha-Zayets/kiro-code --force
```

### Build from Source

```bash
git clone https://github.com/Sasha-Zayets/kiro-code.git
cd kiro-code
cargo build --release
```

## Usage

```bash
# Launch in the current git repository
kiro-code

# Or run via Cargo from source
cargo run --release

# Launch targeting another repository
kiro-code /path/to/your-repo

# Force legacy ACP v2 engine (default is v3)
kiro-code --engine v2 /path/to/your-repo

# Launch with specific agent, model, or effort
kiro-code --agent default --effort high /path/to/your-repo

# Resume an existing session on launch
kiro-code --resume /path/to/your-repo

# Inspect discovered worktrees, .kiro catalog, and MCP config as JSON (no TUI)
./target/release/kiro-code --check-env /path/to/your-repo
```

## Keyboard Shortcuts

### Switching Views (Works Everywhere — Chat Input, Git, Live PTY, Sidebar)

| Shortcut | Action |
| --- | --- |
| `Ctrl+G` | Toggle **Git** view (press again to return to **Chat**) |
| `Ctrl+T` | Toggle **Term** (PTY) view (press again to return to **Chat**) |
| `Ctrl+]` | Return to **Chat** input immediately from anywhere |
| `Ctrl+\` or `Ctrl+Tab` / `Ctrl+Shift+Tab` | Cycle views: `Chat → Git → Term` |
| `Alt+1` / `Alt+2` / `Alt+3` or `Ctrl+1` / `Ctrl+2` / `Ctrl+3` | Direct jump to **Chat** / **Git** / **Term** |

### Global & Workspace Shortcuts

| Shortcut | Action |
| --- | --- |
| `/` | Open interactive slash command palette (in Chat input) |
| `@<query>` | Fuzzy-autocomplete workspace files in prompt |
| `Ctrl+P` | Open Project picker (`Enter` open/import, `Ctrl+D` / `Del` remove saved project, `Ctrl+O` Finder) |
| `Ctrl+K` | Open Worktree switcher / creator palette |
| `Ctrl+B` / `Ctrl+I` | Toggle left Worktrees sidebar / right Inspector sidebar |
| `Ctrl+W` | Focus Projects/Worktrees sidebar (`+` new, `d`/`Del` remove project or env, `Enter` switch) |
| `Ctrl+O` | Expand / collapse all thoughts & tool outputs |
| `Alt+Y` / `Alt+A` / `Alt+N` | Permission card: Allow once / Always allow / Deny |
| `Alt+[` / `Alt+]` and `Alt+-` / `Alt+=` | Resize left sidebar / right Inspector via keyboard |
| `Alt+M` | Toggle mouse capture (for native terminal selection) |
| `Ctrl+R` | Restart active `kiro-cli acp` session |
| `F1` (or `?` in nav mode) | Open Help guide |
| `Ctrl+Q` | Quit cleanly (terminates all ACP process groups & PTYs) |

### Contextual Shortcuts

- **Git View:** `1`/`2`/`3` switch Changes / Branches / Commits · `s` stage/unstage · `S` stage all · `m` commit · `B` diff `base...HEAD` · `r` refresh · `i` Chat · `t` Term · `Esc` back to Chat
- **PTY Term:** `Shift+PgUp` / `Shift+PgDn` scrollback · `Ctrl+T` / `Ctrl+]` return to Chat · `Ctrl+G` switch to Git
- **Nav Mode (after `Esc` in Chat):** `Tab` / `Shift+Tab` cycle focus · `Space` collapse/expand tool block · `T` suspend TUI into full-screen `$SHELL`

### Mouse & Context Menus

The center pane keeps a unified mode bar at the top (`Chat ^] | Git (N) ^G | Term ^T │ project / env [wt]`) so you can click or press shortcuts to switch views within the active project and worktree.

**Right-click** opens a context menu on:
- **Projects (sidebar & `Ctrl+P` picker):** Open · New environment · Rename · **Remove from list (keep files)** *(stops sessions & PTYs; never deletes repository files on disk)*
- **Environments (sidebar):** Switch · New chat tab · Open terminal · Rename · Remove environment
- **Chat & Term tabs:** Rename tab · New tab · Close tab

## Slash Commands

| Command | Description |
| --- | --- |
| `/wt <branch> [--from <base>] [--term] [--carry]` | Create worktree (`<parent>/<repo>.worktrees/<slug>`) or switch to existing, run post-create hooks, and start ACP session |
| `/wt switch <query>` | Switch to an existing worktree |
| `/wt rm [name] [--force]` | Stop ACP + PTY for a worktree and remove it |
| `/wt list` / `/wt term` / `/wt diff [base]` | List worktrees / open PTY / open Git diff |
| `/agent [id]` / `/model [id]` / `/effort [level]` | Switch agent, model, or reasoning effort |
| `/mcp [server]` / `/mcp tools [server]` | Inspect MCP servers or toggle individual tools in `mcp.json` |
| `/autopilot [on\|off]` | Toggle Autopilot vs Supervised mode |
| `/new` / `/resume` / `/fork` / `/compact` / `/recap` / `/export` | Manage Kiro sessions |
| `/restart` / `/stop` / `/clear` / `/help` | Control active session or open help |

## Configuration

Optional configuration file at `~/.config/kiro-code/config.toml` (respects `XDG_CONFIG_HOME`):

```toml
kiro_bin = "kiro-cli"
engine = "v3" # "v3" or "v2"
workspace_trust = "trusted"
worktree_template = "{repo_parent}/{repo_name}.worktrees/{slug}"
auto_clone_deps = true # instant CoW clone of node_modules, vendor, Pods
post_create_copies = [] # extra dirs/files to CoW-clone (e.g. ["apps/web/node_modules", "target"])
post_create_symlinks = [".env", ".env.local"]
# post_create_command = "pnpm install --offline"
# terminal_cmd = ["tmux", "split-window", "-h", "-c", "{cwd}"]
bell_on_attention = true
tick_rate_ms = 33
sidebar_width = 36
inspector_width = 44
git_split_pct = 36
trust_all_tools = false
```

### Worktree Dependencies (CoW Cloning & Per-Repo `.kiro-code.toml`)

Symlinking dependency folders like `node_modules` or PHP `vendor/` breaks tools that call `realpath()` (Vite, Next.js, TypeScript, ESLint, Composer's `vendor/autoload.php` resolving `$baseDir` back to the main repo).

Instead, `kiro-code` uses **Copy-on-Write (CoW / reflink) cloning** (`cp -cRp` on macOS APFS, `cp -a --reflink=always` on Linux Btrfs/XFS):
- Creates a **real, isolated directory** inside the new worktree in ~0.3–2s with near-zero extra disk usage until files diverge.
- With `auto_clone_deps = true` (default), `node_modules`, `vendor`, and `Pods` are automatically CoW-cloned if present in the main repository.
- On filesystems without CoW support (e.g. Linux `ext4` or cross-volume), cloning is safely skipped instead of performing a slow multi-GB copy.
- **Python `.venv`** is intentionally not auto-cloned because virtualenvs hardcode absolute paths in shebangs — use `post_create_command = "uv sync"` instead.

You can override hooks per repository by placing an optional `.kiro-code.toml` in the repository root:

```toml
# <repo_root>/.kiro-code.toml
auto_clone_deps = true
post_create_copies = ["node_modules", "apps/web/node_modules"]
post_create_symlinks = [".env", ".env.local"]
# Examples by stack:
# post_create_command = "composer dump-autoload"   # PHP
# post_create_command = "uv sync"                  # Python
# post_create_command = "pnpm install --offline"   # Node monorepo
```

Persistent workspace state (projects, environments, chat/term tab placeholders, panel widths) is stored in `~/.local/share/kiro-code/state.json` (respects `XDG_DATA_HOME`).

## Documentation for Contributors & AI Agents

- [`AGENTS.md`](./AGENTS.md) — Engineering conventions, module map, invariants, and task recipes for AI coding agents
- [`ARCHITECTURE.md`](./ARCHITECTURE.md) — System architecture, event loop, data flow, and concurrency model
- [`CONTRIBUTING.md`](./CONTRIBUTING.md) — Development setup, guidelines, and PR checklist
- [`.agents/skills/`](./.agents/skills/) — Project-local agent skills (`tui-development`, `acp-protocol`, `git-worktree-ops`, `release-and-qa`)

## License

MIT — see [`LICENSE`](./LICENSE).
