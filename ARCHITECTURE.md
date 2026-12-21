# Architecture

`kiro-code` is an event-driven Rust TUI application with a single-threaded UI state owner (`App`) and asynchronous background actors/workers communicating over unbounded Tokio MPSC channels.

## High-Level Data Flow

```mermaid
flowchart LR
    Term["Terminal Events (crossterm)"] --> Loop["Main Event Loop (src/main.rs)"]
    Tick["33ms Render Tick"] --> Loop
    FsWatch["KiroWatcher (notify)"] --> Loop
    PtyDirty["PtyManager Dirty Signal"] --> Loop
    BgWorkers["spawn_blocking Workers (git / kiro-cli / fs)"] -->|BgEvent| Loop
    Actors["SessionActor Pool (kiro-cli acp)"] -->|RoutedSessionEvent| Loop

    Loop --> App["App State (src/app.rs)"]
    App --> Renderer["Ratatui Renderer (src/ui/*)"]
    Renderer -->|Populates| HitMap["LayoutHitMap"]
    HitMap -->|Click/Drag/Scroll| App
    App -->|Commands| Actors
    App -->|Keystrokes/Resize| Pty["PtyManager (portable-pty + vt100)"]
    App -->|Persist| Disk["state.json / mcp.json / telemetry"]
```

## Core Subsystems

### 1. Main Event Loop (`src/main.rs`)
- Enters raw mode, alternate screen, bracketed paste, and mouse capture.
- Runs a `tokio::select!` loop listening to:
  - Terminal input (`EventStream`: keys, mouse, paste, resize)
  - `RoutedSessionEvent` from ACP session actors
  - `BgEvent` from `spawn_blocking` workers
  - `pty_dirty_rx` (coalesced PTY screen updates)
  - `fs_dirty_rx` (`.kiro` / `~/.kiro` filesystem changes)
  - Periodic tick timer (`config.tick_rate_ms`, default 33ms) for spinners and streaming redraws.
- Supports suspending the TUI into an interactive `$SHELL` (`pending_suspend_shell`) and cleanly restoring raw mode afterward.

### 2. Central State & Input Routing (`src/app.rs`)
- `App` owns all UI state, workspace manifest, active project/environment pointers, `SessionManager`, `PtyManager`, `GitViewState`, `KiroCatalog`, `TelemetryStore`, and `LayoutHitMap`.
- **View Model:**
  - `CenterTab`: `Chat` | `Git` | `Term`
  - `FocusArea`: `Sidebar` | `ChatStream` | `Input` | `GitPane` | `TermPane` | `Inspector`
  - `ModalState`: overlay dialogs (`ProjectPicker`, `NewEnvironment`, `WorktreePalette`, `SearchablePicker`, `ResumePicker`, `McpToolsBrowser`, `FileViewer`, `CommitStaged`, `RenameItem`, `ConfirmDeleteWorktree`, `Help`).
- **Stale Async Protection:**
  - Git diffs use a monotonically increasing `git_view.req_seq` so slow diffs from an earlier cursor position are ignored when they finish.
  - Git snapshots and catalogs verify `worktree == active_worktree().path` before applying.

### 3. ACP Client & Session Actors (`src/acp/`, `src/session/`)
- `SessionManager` manages multiple chat tabs per environment (`env_id`).
- Tabs are **lazily hydrated** from `state.json` on startup (zero child processes spawned until an environment is actually activated).
- Each active chat tab owns a `SessionActor` running a `kiro-cli acp` child process (`transport.rs` + `client.rs`).
- `mapper.rs` normalizes both ACP `v3` and legacy `v2` JSON-RPC notifications into strongly typed `SessionEvent` values (`TextDelta`, `ThoughtDelta`, `ToolCallUpdate`, `PermissionRequest`, `MetadataUpdate`, etc.).
- `SessionState` (`src/session/state.rs`) stores the transcript (`Vec<ChatItem>`), pending permission requests, context percentage, credits, and scroll offsets.

### 4. Git & Worktree Layer (`src/worktree/`)
- Supports two environment kinds (`src/workspace/mod.rs`):
  - **`Worktree`**: isolated git worktree directory (`<repo_parent>/<repo_name>.worktrees/<slug>`), allowing parallel edits, builds, ACP sessions, and PTYs.
  - **`Branch`**: shares the main repository directory and automatically stashes/pops tagged changes (`kiro-code:<env>:<ts>`) when switching branches.
- `read_status_v2` executes `git -c core.quotepath=false --no-optional-locks status --porcelain=v2 --branch --untracked-files=all` in a background thread.
- `load_working_file_diff` renders staged diffs, unstaged diffs, untracked file diffs (via `similar::TextDiff`), and graceful previews for nested git repositories / directories.
- `run_post_create_hooks` (`src/worktree/hooks.rs`) merges global config with optional `<repo_root>/.kiro-code.toml`, performs fast Copy-on-Write (reflink) cloning of dependency directories (`node_modules`, `vendor`, `Pods`, plus `post_create_copies`), symlinks env files (`post_create_symlinks`), and runs optional `post_create_command` with captured output.

### 5. Embedded PTY Terminal (`src/terminal/`)
- `PtyManager` manages multiple shell tabs per environment.
- Each tab spawns `$SHELL` inside `portable-pty`, reads output on a background thread into a `Mutex<vt100::Parser>`, and notifies the UI loop via `pty_dirty_tx`.
- `src/ui/term_view.rs` renders the `vt100::Screen` directly into the Ratatui `Buffer`, preserving colors, bold/italic/underline, cursor position, and scrollback.

### 6. Kiro Filesystem & MCP Management (`src/kiro_fs/`)
- `KiroCatalog::scan` inspects both workspace `.kiro/` and global `~/.kiro/` for agents, skills, steering docs, hooks, and MCP servers.
- `mcp.rs` performs atomic, field-preserving edits to `mcp.json` (`disabled`, `disabledTools`, `autoApprove`).
- `cli_discovery.rs` inspects `kiro-cli` version and subcommands asynchronously and caches capabilities.

### 7. UI & Hit-Testing (`src/ui/`)
- Every frame clears `app.hit_map` and renders:
  1. Top bar (`top_bar.rs`)
  2. Optional left Worktrees sidebar (`sidebar.rs`)
  3. Center pane (`chat.rs` / `git_view.rs` / `term_view.rs`)
  4. Optional right Inspector (`inspector.rs`)
  5. Optional bottom toast
  6. Optional centered modal (`modals.rs`)
  7. Optional text selection highlight overlay (`mod.rs`)
- Mouse clicks, wheel events, divider drags, and drag-to-copy read directly from `app.hit_map`.
