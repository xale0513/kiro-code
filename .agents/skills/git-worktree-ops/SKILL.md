---
name: git-worktree-ops
description: Guide for working on git worktrees, Branch-mode auto-stash switching, porcelain v2 status parsing, and async diff loading in kiro-code. Use when modifying Git view, diff rendering, or worktree lifecycle.
---

# Git & Worktree Operations in `kiro-code`

## Core Files
- `src/worktree/git.rs` — `discover_repo_roots`, `list_worktrees_fast`, `list_worktrees`, `read_status_v2`, `parse_status_porcelain_v2`, `load_git_view_snapshot`, `create_worktree`, `remove_worktree`, `switch_branch_with_stash`.
- `src/worktree/diff.rs` — `load_working_file_diff`, `load_commit_diff`, `load_branch_comparison_diff`, `render_inline_file_diff`.
- `src/worktree/hooks.rs` — Copy-on-Write (CoW/reflink) dependency cloning (`auto_clone_deps` for `node_modules`, `vendor`, `Pods`, plus `post_create_copies`), symlinks (`.env`, `.env.local`), optional `post_create_command`, and repo-local `.kiro-code.toml` overrides.
- `src/workspace/mod.rs` — `WorkspaceManifest`, `EnvKind::Worktree` vs `EnvKind::Branch`, `slugify_env_to_branch`.

## Rules to Follow

1. **Always Run Git Commands Off the UI Thread:**
   - Wrap `read_status_v2`, `load_git_view_snapshot`, `load_working_file_diff`, `list_worktrees`, and `list_tracked_files` in `tokio::task::spawn_blocking` and report results via `BgEvent`.
   - Guard diff responses with `git_view.req_seq` to discard stale async results.

2. **Nested Files & UTF-8 Paths:**
   - `read_status_v2` MUST use `-c core.quotepath=false`, `--no-optional-locks`, `--porcelain=v2`, `--branch`, and `--untracked-files=all` so nested untracked files appear individually and non-ASCII filenames are not octal-escaped.
   - `parse_status_porcelain_v2` MUST parse `1 ` (9 fields), `2 ` (10 fields), `u ` (11 fields), and `? ` (untracked), unquoting quoted paths.
   - `load_working_file_diff` MUST handle `full.is_dir()` safely (nested git repos or empty untracked directories) without returning an OS error.

3. **Protect User Work on Destructive Operations:**
   - Never delete the main worktree (`remove_worktree` enforces `target_canon != main_canon`).
   - Refuse deleting a dirty worktree unless `force == true` (explicit user confirmation).
   - In `Branch` mode, always stash dirty changes with a tagged label (`kiro-code:<env>:<ts>`) before checkout and pop on return.

4. **Preserve Cursor on Refresh:**
   - When `BgEvent::GitSnapshotUpdated` arrives, clamp `git_view.cursor` to the new list length instead of resetting to `0`.

5. **Worktree Post-Create Hooks Safety:**
   - Never symlink heavy dependency dirs (`node_modules`, `vendor`, `Pods`) by default — use `cow_clone_path` (`cp -cRp` on macOS APFS / `cp -a --reflink=always` on Linux) and clean up partial targets if CoW is unsupported.
   - Always validate relative hook paths with `is_safe_relative_path` (no absolute paths or `..`).
   - Always run `post_create_command` with `.output()` (never `.status()`) so child stdout/stderr does not corrupt the Ratatui screen.
