use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};

use crate::config::AppConfig;
use crate::worktree::hooks::run_post_create_hooks;

#[derive(Debug, Clone, Default)]
pub struct WorktreeGitSummary {
    pub staged: usize,
    pub modified: usize,
    pub untracked: usize,
    pub ahead: usize,
    pub behind: usize,
}

impl WorktreeGitSummary {
    pub fn is_dirty(&self) -> bool {
        self.staged > 0 || self.modified > 0 || self.untracked > 0
    }

    pub fn compact_badge(&self) -> String {
        let mut parts = Vec::new();
        if self.staged > 0 {
            parts.push(format!("+{}", self.staged));
        }
        if self.modified > 0 {
            parts.push(format!("M{}", self.modified));
        }
        if self.untracked > 0 {
            parts.push(format!("?{}", self.untracked));
        }
        if self.ahead > 0 {
            parts.push(format!("↑{}", self.ahead));
        }
        if self.behind > 0 {
            parts.push(format!("↓{}", self.behind));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("[{}]", parts.join(" "))
        }
    }
}

#[derive(Debug, Clone)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    pub head: String,
    pub branch: Option<String>,
    pub is_main: bool,
    pub is_detached: bool,
    pub is_locked: bool,
    pub summary: WorktreeGitSummary,
}

impl WorktreeInfo {
    pub fn display_name(&self) -> String {
        let base = if let Some(b) = &self.branch {
            b.clone()
        } else if let Some(name) = self.path.file_name().and_then(|s| s.to_str()) {
            if self.is_detached && !self.head.is_empty() {
                format!("{name}@{}", self.head)
            } else {
                name.to_string()
            }
        } else {
            self.path.to_string_lossy().to_string()
        };
        if self.is_locked {
            format!("{base} 🔒")
        } else {
            base
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChangedFile {
    pub code: String,
    pub path: String,
    pub staged: bool,
    pub is_untracked: bool,
}

#[derive(Debug, Clone)]
pub struct BranchInfo {
    pub name: String,
    pub is_current: bool,
    pub is_remote: bool,
    pub upstream: Option<String>,
    pub worktree_path: Option<PathBuf>,
    pub subject: String,
}

#[derive(Debug, Clone)]
pub struct CommitInfo {
    pub sha: String,
    pub short_sha: String,
    pub author: String,
    pub rel_time: String,
    pub subject: String,
}

#[derive(Debug, Clone, Default)]
pub struct GitViewSnapshot {
    pub changed_files: Vec<ChangedFile>,
    pub branches: Vec<BranchInfo>,
    pub commits: Vec<CommitInfo>,
    pub default_base: String,
}

/// Resolves the main worktree root and the current worktree root for `start_dir`.
pub fn discover_repo_roots(start_dir: &Path) -> Result<(PathBuf, PathBuf)> {
    let toplevel_out = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(start_dir)
        .output()
        .context("failed to execute git")?;

    if !toplevel_out.status.success() {
        let fallback = fs::canonicalize(start_dir).unwrap_or_else(|_| start_dir.to_path_buf());
        return Ok((fallback.clone(), fallback));
    }

    let current_wt = PathBuf::from(String::from_utf8_lossy(&toplevel_out.stdout).trim());
    let current_wt = fs::canonicalize(&current_wt).unwrap_or(current_wt);

    let common_out = Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(&current_wt)
        .output()?;
    if common_out.status.success() {
        let common_dir = PathBuf::from(String::from_utf8_lossy(&common_out.stdout).trim());
        if let Some(main_root) = common_dir.parent() {
            let main_canon = fs::canonicalize(main_root).unwrap_or_else(|_| main_root.to_path_buf());
            return Ok((main_canon, current_wt));
        }
    }

    Ok((current_wt.clone(), current_wt))
}

/// Fast (<5ms) worktree list without walking working trees for `git status`.
pub fn list_worktrees_fast(main_root: &Path) -> Result<Vec<WorktreeInfo>> {
    let out = Command::new("git")
        .args(["worktree", "list", "--porcelain"])
        .current_dir(main_root)
        .output()
        .context("failed to run `git worktree list --porcelain`")?;

    if !out.status.success() {
        return Ok(vec![WorktreeInfo {
            path: main_root.to_path_buf(),
            head: String::new(),
            branch: Some(
                main_root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("workspace")
                    .to_string(),
            ),
            is_main: true,
            is_detached: false,
            is_locked: false,
            summary: WorktreeGitSummary::default(),
        }]);
    }

    let raw = String::from_utf8_lossy(&out.stdout);
    Ok(parse_worktree_porcelain(&raw, main_root))
}

/// Full worktree list enriched with `git status` per worktree (run in `spawn_blocking`, never on UI thread).
pub fn list_worktrees(main_root: &Path) -> Result<Vec<WorktreeInfo>> {
    let mut items = list_worktrees_fast(main_root)?;
    for wt in &mut items {
        if wt.path.exists() {
            let (summary, _) = read_status_v2(&wt.path);
            wt.summary = summary;
        }
    }
    Ok(items)
}

pub fn parse_worktree_porcelain(raw: &str, main_root: &Path) -> Vec<WorktreeInfo> {
    let mut out = Vec::new();
    let mut cur_path: Option<PathBuf> = None;
    let mut cur_head = String::new();
    let mut cur_branch: Option<String> = None;
    let mut cur_detached = false;
    let mut cur_locked = false;
    let mut cur_bare = false;

    let flush = |out: &mut Vec<WorktreeInfo>,
                 path: Option<PathBuf>,
                 head: String,
                 branch: Option<String>,
                 detached: bool,
                 locked: bool,
                 bare: bool| {
        if bare {
            return;
        }
        if let Some(p) = path {
            let canon = fs::canonicalize(&p).unwrap_or(p);
            let is_main = canon == main_root || out.is_empty();
            out.push(WorktreeInfo {
                path: canon,
                head,
                branch,
                is_main,
                is_detached: detached,
                is_locked: locked,
                summary: WorktreeGitSummary::default(),
            });
        }
    };

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(
                &mut out,
                cur_path.take(),
                std::mem::take(&mut cur_head),
                cur_branch.take(),
                cur_detached,
                cur_locked,
                cur_bare,
            );
            cur_detached = false;
            cur_locked = false;
            cur_bare = false;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("worktree ") {
            if cur_path.is_some() {
                flush(
                    &mut out,
                    cur_path.take(),
                    std::mem::take(&mut cur_head),
                    cur_branch.take(),
                    cur_detached,
                    cur_locked,
                    cur_bare,
                );
                cur_detached = false;
                cur_locked = false;
                cur_bare = false;
            }
            cur_path = Some(PathBuf::from(rest));
        } else if let Some(rest) = trimmed.strip_prefix("HEAD ") {
            cur_head = rest.chars().take(8).collect();
        } else if let Some(rest) = trimmed.strip_prefix("branch ") {
            let short = rest.strip_prefix("refs/heads/").unwrap_or(rest);
            cur_branch = Some(short.to_string());
        } else if trimmed == "detached" {
            cur_detached = true;
        } else if trimmed.starts_with("locked") {
            cur_locked = true;
        } else if trimmed == "bare" {
            cur_bare = true;
        }
    }
    flush(
        &mut out,
        cur_path,
        cur_head,
        cur_branch,
        cur_detached,
        cur_locked,
        cur_bare,
    );
    out
}

pub fn read_status_v2(worktree: &Path) -> (WorktreeGitSummary, Vec<ChangedFile>) {
    let out = Command::new("git")
        .args([
            "-c",
            "core.quotepath=false",
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=all",
        ])
        .current_dir(worktree)
        .output();

    let Ok(out) = out else {
        return (WorktreeGitSummary::default(), Vec::new());
    };
    if !out.status.success() {
        return (WorktreeGitSummary::default(), Vec::new());
    }
    parse_status_porcelain_v2(&String::from_utf8_lossy(&out.stdout))
}

fn unquote_git_path(raw: &str) -> String {
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('t') => out.push('\t'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(ch);
            }
        }
        out
    } else {
        raw.to_string()
    }
}

pub fn parse_status_porcelain_v2(raw: &str) -> (WorktreeGitSummary, Vec<ChangedFile>) {
    let mut summary = WorktreeGitSummary::default();
    let mut files = Vec::new();

    for line in raw.lines() {
        if let Some(ab) = line.strip_prefix("# branch.ab ") {
            for tok in ab.split_whitespace() {
                if let Some(a) = tok.strip_prefix('+') {
                    summary.ahead = a.parse().unwrap_or(0);
                } else if let Some(b) = tok.strip_prefix('-') {
                    summary.behind = b.parse().unwrap_or(0);
                }
            }
        } else if let Some(rest) = line.strip_prefix("? ") {
            summary.untracked += 1;
            files.push(ChangedFile {
                code: "?".to_string(),
                path: unquote_git_path(rest),
                staged: false,
                is_untracked: true,
            });
        } else if line.starts_with("1 ") || line.starts_with("2 ") || line.starts_with("u ") {
            let expected_fields = if line.starts_with("2 ") {
                10
            } else if line.starts_with("u ") {
                11
            } else {
                9
            };
            let parts: Vec<&str> = line.splitn(expected_fields, ' ').collect();
            if parts.len() >= expected_fields {
                let xy = parts[1];
                let path_raw = parts.last().copied().unwrap_or("");
                let path = unquote_git_path(path_raw.split('\t').next().unwrap_or(path_raw));
                let mut chars = xy.chars();
                let x = chars.next().unwrap_or('.');
                let y = chars.next().unwrap_or('.');
                if x != '.' {
                    summary.staged += 1;
                    files.push(ChangedFile {
                        code: x.to_string(),
                        path: path.clone(),
                        staged: true,
                        is_untracked: false,
                    });
                }
                if y != '.' {
                    summary.modified += 1;
                    files.push(ChangedFile {
                        code: y.to_string(),
                        path,
                        staged: false,
                        is_untracked: false,
                    });
                }
            }
        }
    }
    (summary, files)
}

pub fn create_worktree(
    main_root: &Path,
    cfg: &AppConfig,
    branch: &str,
    base: Option<&str>,
) -> Result<(PathBuf, Vec<String>)> {
    let branch = branch.trim();
    if branch.is_empty() {
        bail!("branch name cannot be empty");
    }

    // Ensure repository has at least one commit; otherwise git worktree add cannot branch.
    let head_ok = Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", "HEAD"])
        .current_dir(main_root)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !head_ok {
        bail!("repository has no commits yet; create an initial commit before adding worktrees");
    }

    let target_path = cfg.render_worktree_path(main_root, branch);
    if target_path.exists() {
        let canon = fs::canonicalize(&target_path).unwrap_or(target_path);
        return Ok((canon, vec!["reused existing directory".to_string()]));
    }
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }

    let branch_exists = Command::new("git")
        .args([
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ])
        .current_dir(main_root)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);

    let target_str = target_path.to_string_lossy().to_string();
    let out = if branch_exists {
        Command::new("git")
            .args(["worktree", "add", &target_str, branch])
            .current_dir(main_root)
            .output()?
    } else {
        let mut cmd = Command::new("git");
        cmd.args(["worktree", "add", "-b", branch, &target_str]);
        if let Some(b) = base.or(cfg.default_base_branch.as_deref())
            && !b.trim().is_empty()
        {
            cmd.arg(b.trim());
        }
        cmd.current_dir(main_root).output()?
    };

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("git worktree add failed: {stderr}");
    }

    let canon = fs::canonicalize(&target_path).unwrap_or(target_path);
    let hook_notes = run_post_create_hooks(main_root, &canon, cfg).unwrap_or_default();
    Ok((canon, hook_notes))
}

pub fn remove_worktree(main_root: &Path, target: &Path, force: bool) -> Result<()> {
    let main_canon = fs::canonicalize(main_root).unwrap_or_else(|_| main_root.to_path_buf());
    let target_canon = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    if target_canon == main_canon {
        bail!("cannot remove the main repository worktree");
    }

    if !force && target_canon.exists() {
        let (summary, _) = read_status_v2(&target_canon);
        if summary.is_dirty() {
            bail!(
                "worktree has uncommitted changes {}; pass --force (or confirm force delete)",
                summary.compact_badge()
            );
        }
    }

    let target_str = target_canon.to_string_lossy().to_string();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&target_str);

    let out = Command::new("git")
        .args(&args)
        .current_dir(&main_canon)
        .output()?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("git worktree remove failed: {stderr}");
    }
    Ok(())
}

pub fn load_git_view_snapshot(
    worktree: &Path,
    all_worktrees: &[WorktreeInfo],
) -> GitViewSnapshot {
    let (_, changed_files) = read_status_v2(worktree);

    let mut branch_to_wt: HashMap<String, PathBuf> = HashMap::new();
    for wt in all_worktrees {
        if let Some(b) = &wt.branch {
            branch_to_wt.insert(b.clone(), wt.path.clone());
        }
    }

    let mut branches = Vec::new();
    if let Ok(out) = Command::new("git")
        .args([
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(HEAD)|%(refname:short)|%(refname)|%(upstream:short)|%(contents:subject)",
            "refs/heads",
            "refs/remotes",
        ])
        .current_dir(worktree)
        .output()
        && out.status.success()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines().take(80) {
            let cols: Vec<&str> = line.splitn(5, '|').collect();
            if cols.len() < 5 {
                continue;
            }
            let name = cols[1].to_string();
            if name.ends_with("/HEAD") {
                continue;
            }
            let is_remote = cols[2].starts_with("refs/remotes/");
            let is_current = cols[0].trim() == "*";
            let upstream = (!cols[3].is_empty()).then(|| cols[3].to_string());
            let worktree_path = branch_to_wt.get(&name).cloned();
            branches.push(BranchInfo {
                name,
                is_current,
                is_remote,
                upstream,
                worktree_path,
                subject: cols[4].to_string(),
            });
        }
    }

    let mut commits = Vec::new();
    if let Ok(out) = Command::new("git")
        .args([
            "log",
            "-n",
            "60",
            "--format=%H|%h|%an|%cr|%s",
        ])
        .current_dir(worktree)
        .output()
        && out.status.success()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let cols: Vec<&str> = line.splitn(5, '|').collect();
            if cols.len() < 5 {
                continue;
            }
            commits.push(CommitInfo {
                sha: cols[0].to_string(),
                short_sha: cols[1].to_string(),
                author: cols[2].to_string(),
                rel_time: cols[3].to_string(),
                subject: cols[4].to_string(),
            });
        }
    }

    let default_base = branches
        .iter()
        .find(|b| !b.is_remote && (b.name == "main" || b.name == "master" || b.name == "develop"))
        .map(|b| b.name.clone())
        .unwrap_or_else(|| "HEAD~1".to_string());

    GitViewSnapshot {
        changed_files,
        branches,
        commits,
        default_base,
    }
}

pub fn toggle_stage_file(worktree: &Path, file: &ChangedFile) -> Result<()> {
    let out = if file.staged {
        Command::new("git")
            .args(["restore", "--staged", "--", &file.path])
            .current_dir(worktree)
            .output()?
    } else {
        Command::new("git")
            .args(["add", "--", &file.path])
            .current_dir(worktree)
            .output()?
    };
    if !out.status.success() {
        return Err(anyhow!(
            "{}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

pub fn stage_all(worktree: &Path) -> Result<()> {
    let out = Command::new("git")
        .args(["add", "-A"])
        .current_dir(worktree)
        .output()?;
    if !out.status.success() {
        return Err(anyhow!(
            "{}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

pub fn commit_staged(worktree: &Path, message: &str) -> Result<String> {
    let msg = message.trim();
    if msg.is_empty() {
        bail!("commit message cannot be empty");
    }
    let out = Command::new("git")
        .args(["commit", "-m", msg])
        .current_dir(worktree)
        .output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or("committed")
        .to_string())
}

pub fn checkout_branch(worktree: &Path, branch: &str) -> Result<()> {
    let local_name = branch.strip_prefix("origin/").unwrap_or(branch);
    let out = Command::new("git")
        .args(["checkout", local_name])
        .current_dir(worktree)
        .output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// Switches a `Branch`-mode environment safely:
/// - if `repo_root` is currently on a different branch and has dirty changes, stashes them under
///   a tagged label and returns `Some(saved_label)` so the caller can persist it on the old env;
/// - checks out `target_branch` (creating it if `create_if_missing` and it doesn't exist);
/// - if `pop_stash_label` is provided, pops the matching stash onto the target branch.
pub fn switch_branch_with_stash(
    repo_root: &Path,
    target_branch: &str,
    from_env_name: &str,
    create_if_missing: bool,
    pop_stash_label: Option<&str>,
) -> Result<(Option<String>, bool)> {
    let cur_out = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(repo_root)
        .output()
        .context("failed to read current git branch")?;
    let current_branch = String::from_utf8_lossy(&cur_out.stdout).trim().to_string();

    if current_branch == target_branch && !create_if_missing {
        return Ok((None, false));
    }

    let mut saved_stash: Option<String> = None;
    let (summary, _) = read_status_v2(repo_root);
    if summary.is_dirty() && current_branch != target_branch {
        let label = format!(
            "kiro-code:{}:{}",
            from_env_name.replace(':', "-"),
            chrono::Utc::now().timestamp()
        );
        let stash_out = Command::new("git")
            .args(["stash", "push", "-u", "-m", &label])
            .current_dir(repo_root)
            .output()?;
        if stash_out.status.success() {
            let stdout = String::from_utf8_lossy(&stash_out.stdout);
            if !stdout.contains("No local changes") {
                saved_stash = Some(label);
            }
        }
    }

    let exists = Command::new("git")
        .args([
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{target_branch}"),
        ])
        .current_dir(repo_root)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);

    let co_out = if exists {
        Command::new("git")
            .args(["checkout", target_branch])
            .current_dir(repo_root)
            .output()?
    } else if create_if_missing {
        Command::new("git")
            .args(["checkout", "-b", target_branch])
            .current_dir(repo_root)
            .output()?
    } else {
        Command::new("git")
            .args(["checkout", target_branch])
            .current_dir(repo_root)
            .output()?
    };

    if !co_out.status.success() {
        bail!(
            "git checkout `{target_branch}` failed: {}",
            String::from_utf8_lossy(&co_out.stderr).trim()
        );
    }

    let mut popped = false;
    if let Some(lbl) = pop_stash_label
        && let Ok(list_out) = Command::new("git")
            .args(["stash", "list", "--format=%gd|%s"])
            .current_dir(repo_root)
            .output()
        && list_out.status.success()
    {
        for line in String::from_utf8_lossy(&list_out.stdout).lines() {
            if let Some((gd, subj)) = line.split_once('|')
                && subj.contains(lbl)
            {
                let pop_out = Command::new("git")
                    .args(["stash", "pop", gd.trim()])
                    .current_dir(repo_root)
                    .output();
                if let Ok(po) = pop_out
                    && po.status.success()
                {
                    popped = true;
                }
                break;
            }
        }
    }

    Ok((saved_stash, popped))
}

/// Lists tracked workspace files for `@file` prompt fuzzy-completion (run in `spawn_blocking`).
pub fn list_tracked_files(worktree: &Path) -> Vec<String> {
    let Ok(out) = Command::new("git")
        .args(["--no-optional-locks", "ls-files"])
        .current_dir(worktree)
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .take(8000)
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_worktree_porcelain_blocks() {
        let sample = "\
worktree /tmp/my-app
HEAD 1234567890abcdef
branch refs/heads/main

worktree /tmp/my-app.worktrees/feat-cart
HEAD fedcba0987654321
branch refs/heads/feat/cart
";
        let list = parse_worktree_porcelain(sample, Path::new("/tmp/my-app"));
        assert_eq!(list.len(), 2);
        assert!(list[0].is_main);
        assert_eq!(list[0].branch.as_deref(), Some("main"));
        assert_eq!(list[1].branch.as_deref(), Some("feat/cart"));
        assert!(!list[1].is_main);
    }

    #[test]
    fn parses_status_porcelain_v2() {
        let sample = "\
# branch.oid 123456
# branch.head feat/cart
# branch.ab +2 -1
1 M. N... 100644 100644 100644 aaa bbb src/main.rs
1 .M N... 100644 100644 100644 aaa bbb src/ui.rs
? notes.txt
";
        let (sum, files) = parse_status_porcelain_v2(sample);
        assert_eq!(sum.ahead, 2);
        assert_eq!(sum.behind, 1);
        assert_eq!(sum.staged, 1);
        assert_eq!(sum.modified, 1);
        assert_eq!(sum.untracked, 1);
        assert_eq!(files.len(), 3);
    }

    #[test]
    fn parses_nested_untracked_and_unmerged_paths() {
        let sample = "\
? src/nested/dir/file.rs
? \"src/nested/my \\\"quoted\\\" file.rs\"
u UU N... 100644 100644 100644 100644 aaa bbb ccc src/nested/conflict.rs
";
        let (sum, files) = parse_status_porcelain_v2(sample);
        assert_eq!(sum.untracked, 2);
        assert_eq!(files[0].path, "src/nested/dir/file.rs");
        assert_eq!(files[1].path, "src/nested/my \"quoted\" file.rs");
        assert_eq!(files[2].path, "src/nested/conflict.rs");
        assert_eq!(files[3].path, "src/nested/conflict.rs");
    }
}
