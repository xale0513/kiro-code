use std::fs;
use std::path::Path;
use std::process::Command;

use similar::TextDiff;

use crate::acp::FileDiff;
use crate::worktree::git::ChangedFile;

pub fn render_inline_file_diff(diff: &FileDiff, max_lines: usize) -> Vec<String> {
    let text_diff = TextDiff::from_lines(&diff.old_text, &diff.new_text);
    let mut lines = Vec::new();
    for group in text_diff.grouped_ops(2) {
        if !lines.is_empty() {
            lines.push("@@ ... @@".to_string());
        }
        for op in group {
            for change in text_diff.iter_changes(&op) {
                let sign = match change.tag() {
                    similar::ChangeTag::Delete => '-',
                    similar::ChangeTag::Insert => '+',
                    similar::ChangeTag::Equal => ' ',
                };
                let val = change.value().trim_end_matches(&['\r', '\n'][..]);
                lines.push(format!("{sign}{val}"));
                if lines.len() >= max_lines {
                    lines.push("… (diff truncated)".to_string());
                    return lines;
                }
            }
        }
    }
    lines
}

pub fn load_working_file_diff(worktree: &Path, file: &ChangedFile) -> String {
    if file.is_untracked {
        let full = worktree.join(&file.path);
        if full.is_dir() {
            if full.join(".git").exists() {
                let status = run_git_capture(&full, &["status", "--short"]);
                let diff = run_git_capture(&full, &["diff"]);
                return format!(
                    "--- nested git repository: {} ---\n{}\n\n{}",
                    file.path, status, diff
                );
            }
            let mut entries = Vec::new();
            collect_dir_preview(&full, &full, &mut entries, 80);
            return if entries.is_empty() {
                format!("(empty untracked directory: {})", file.path)
            } else {
                format!(
                    "--- untracked directory: {} ---\n{}",
                    file.path,
                    entries.join("\n")
                )
            };
        }
        match fs::read_to_string(&full) {
            Ok(content) => {
                let diff = TextDiff::from_lines("", &content);
                diff.unified_diff()
                    .context_radius(3)
                    .header("/dev/null", &format!("b/{}", file.path))
                    .to_string()
            }
            Err(err) => format!("(binary or unreadable untracked file: {err})"),
        }
    } else if file.staged {
        run_git_capture(
            worktree,
            &["diff", "--cached", "--submodule=diff", "--", &file.path],
        )
    } else {
        run_git_capture(
            worktree,
            &["diff", "--submodule=diff", "--", &file.path],
        )
    }
}

fn collect_dir_preview(root: &Path, dir: &Path, out: &mut Vec<String>, limit: usize) {
    if out.len() >= limit {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if out.len() >= limit {
            out.push("… (truncated)".to_string());
            return;
        }
        let rel = p.strip_prefix(root).unwrap_or(&p);
        if p.is_dir() {
            collect_dir_preview(root, &p, out, limit);
        } else {
            out.push(format!("+ {}", rel.display()));
        }
    }
}

pub fn load_commit_diff(worktree: &Path, sha: &str) -> String {
    run_git_capture(worktree, &["show", "--stat", "--patch", sha])
}

pub fn load_branch_comparison_diff(worktree: &Path, base_branch: &str) -> String {
    let range = format!("{base_branch}...HEAD");
    run_git_capture(worktree, &["diff", "--stat", "--patch", &range])
}

fn run_git_capture(cwd: &Path, args: &[&str]) -> String {
    match Command::new("git")
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .current_dir(cwd)
        .output()
    {
        Ok(out) => {
            let s = String::from_utf8_lossy(&out.stdout).to_string();
            if s.trim().is_empty() {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                if err.is_empty() {
                    "(no diff differences)".to_string()
                } else {
                    err
                }
            } else {
                s
            }
        }
        Err(err) => format!("git error: {err}"),
    }
}
