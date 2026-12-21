use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path};
use std::process::Command;

use anyhow::Result;

use crate::config::AppConfig;

/// Common heavy dependency directories that break when symlinked (due to `realpath()` in Node/PHP/etc.)
/// but work seamlessly when cloned via filesystem Copy-on-Write (APFS `cp -cRp` / Linux `--reflink=always`).
/// Note: Python `.venv` is intentionally excluded because it hardcodes absolute shebang paths.
const AUTO_CLONE_CANDIDATES: &[&str] = &["node_modules", "vendor", "Pods"];

enum CowCloneOutcome {
    Cloned,
    Unsupported(String),
}

pub fn run_post_create_hooks(
    main_root: &Path,
    new_worktree: &Path,
    cfg: &AppConfig,
) -> Result<Vec<String>> {
    let effective = cfg.effective_hooks(main_root);
    let mut notes = Vec::new();

    // 1. Copy-on-Write (reflink) clones for dependency directories & configured `post_create_copies`
    let symlink_set: HashSet<&str> = effective
        .post_create_symlinks
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();

    let mut copy_targets: Vec<String> = Vec::new();
    let mut seen_copies: HashSet<String> = HashSet::new();
    for rel in &effective.post_create_copies {
        let trimmed = rel.trim();
        if !trimmed.is_empty() && seen_copies.insert(trimmed.to_string()) {
            copy_targets.push(trimmed.to_string());
        }
    }
    if effective.auto_clone_deps {
        for &cand in AUTO_CLONE_CANDIDATES {
            if !symlink_set.contains(cand) && seen_copies.insert(cand.to_string()) {
                copy_targets.push(cand.to_string());
            }
        }
    }

    for rel in &copy_targets {
        if !is_safe_relative_path(rel) {
            continue;
        }
        let src = main_root.join(rel);
        let dst = new_worktree.join(rel);
        if src.exists() && !dst.exists() {
            if let Some(parent) = dst.parent() {
                let _ = fs::create_dir_all(parent);
            }
            match cow_clone_path(&src, &dst) {
                CowCloneOutcome::Cloned => notes.push(format!("cloned {rel} (CoW)")),
                CowCloneOutcome::Unsupported(reason) => {
                    tracing::info!("CoW clone skipped for {rel}: {reason}");
                    notes.push(format!("skipped {rel} (CoW unsupported)"));
                }
            }
        }
    }

    // 2. Symlinks (e.g. `.env`, `.env.local`)
    for rel in &effective.post_create_symlinks {
        let trimmed = rel.trim();
        if !is_safe_relative_path(trimmed) {
            continue;
        }
        let src = main_root.join(trimmed);
        let dst = new_worktree.join(trimmed);
        if src.exists() && !dst.exists() {
            if let Some(parent) = dst.parent() {
                let _ = fs::create_dir_all(parent);
            }
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&src, &dst)?;
                notes.push(format!("symlinked {trimmed}"));
            }
            #[cfg(not(unix))]
            {
                fs::copy(&src, &dst)?;
                notes.push(format!("copied {trimmed}"));
            }
        }
    }

    // 3. Optional post-create shell command (captured via `.output()` so it never corrupts TUI)
    if let Some(cmd_str) = &effective.post_create_command
        && !cmd_str.trim().is_empty()
    {
        let out = Command::new("sh")
            .arg("-c")
            .arg(cmd_str)
            .current_dir(new_worktree)
            .output()?;
        if out.status.success() {
            notes.push("post_create_command ok".to_string());
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let first_line = stderr.lines().next().unwrap_or("").trim();
            if first_line.is_empty() {
                notes.push(format!("post_create_command exited with {}", out.status));
            } else {
                notes.push(format!("post_create_command failed: {first_line}"));
            }
        }
    }

    Ok(notes)
}

fn is_safe_relative_path(rel: &str) -> bool {
    if rel.is_empty() {
        return false;
    }
    let p = Path::new(rel);
    if p.is_absolute() {
        return false;
    }
    p.components()
        .all(|c| !matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
}

fn cow_clone_path(src: &Path, dst: &Path) -> CowCloneOutcome {
    #[cfg(target_os = "macos")]
    let out = Command::new("cp").arg("-cRp").arg(src).arg(dst).output();

    #[cfg(target_os = "linux")]
    let out = Command::new("cp")
        .arg("-a")
        .arg("--reflink=always")
        .arg(src)
        .arg(dst)
        .output();

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (src, dst);
        return CowCloneOutcome::Unsupported("OS does not support CoW reflink clone".to_string());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    match out {
        Ok(res) if res.status.success() => CowCloneOutcome::Cloned,
        Ok(res) => {
            cleanup_partial_target(dst);
            let err = String::from_utf8_lossy(&res.stderr).trim().to_string();
            CowCloneOutcome::Unsupported(if err.is_empty() {
                format!("cp exited with {}", res.status)
            } else {
                err
            })
        }
        Err(err) => {
            cleanup_partial_target(dst);
            CowCloneOutcome::Unsupported(err.to_string())
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn cleanup_partial_target(dst: &Path) {
    if let Ok(meta) = fs::symlink_metadata(dst) {
        if meta.is_dir() {
            let _ = fs::remove_dir_all(dst);
        } else {
            let _ = fs::remove_file(dst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn rejects_unsafe_relative_paths() {
        assert!(is_safe_relative_path("node_modules"));
        assert!(is_safe_relative_path("apps/web/node_modules"));
        assert!(!is_safe_relative_path(""));
        assert!(!is_safe_relative_path("/etc/passwd"));
        assert!(!is_safe_relative_path("../escape"));
    }

    #[test]
    fn auto_clones_deps_as_isolated_real_dirs_and_symlinks_env() {
        let base = std::env::temp_dir().join(format!("kiro-code-hooks-{}", Uuid::new_v4()));
        let main_root = base.join("main");
        let new_wt = base.join("wt");
        fs::create_dir_all(main_root.join("node_modules/pkg")).unwrap();
        fs::create_dir_all(main_root.join("vendor/composer")).unwrap();
        fs::create_dir_all(&new_wt).unwrap();
        fs::write(main_root.join("node_modules/pkg/index.js"), "module.exports = 1;").unwrap();
        fs::write(main_root.join("vendor/autoload.php"), "<?php // autoload").unwrap();
        fs::write(main_root.join(".env"), "APP_ENV=dev\n").unwrap();

        let cfg = AppConfig::default();
        let notes = run_post_create_hooks(&main_root, &new_wt, &cfg).unwrap();

        // `.env` is symlinked
        assert!(new_wt.join(".env").exists());
        assert!(
            fs::symlink_metadata(new_wt.join(".env"))
                .unwrap()
                .file_type()
                .is_symlink()
        );

        // On CoW-capable filesystems (macOS APFS / Linux Btrfs/XFS), deps are cloned as real dirs
        if notes.iter().any(|n| n.contains("cloned node_modules")) {
            let wt_nm = new_wt.join("node_modules");
            assert!(wt_nm.is_dir());
            assert!(!fs::symlink_metadata(&wt_nm).unwrap().file_type().is_symlink());
            // Mutating the worktree copy must NOT mutate main_root
            fs::write(wt_nm.join("pkg/index.js"), "module.exports = 2;").unwrap();
            assert_eq!(
                fs::read_to_string(main_root.join("node_modules/pkg/index.js")).unwrap(),
                "module.exports = 1;"
            );
            assert!(new_wt.join("vendor/autoload.php").exists());
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn repo_local_kiro_code_toml_overrides_global_hooks() {
        let base = std::env::temp_dir().join(format!("kiro-code-repo-cfg-{}", Uuid::new_v4()));
        let main_root = base.join("main");
        let new_wt = base.join("wt");
        fs::create_dir_all(main_root.join("node_modules/pkg")).unwrap();
        fs::create_dir_all(&new_wt).unwrap();
        fs::write(
            main_root.join(".kiro-code.toml"),
            "auto_clone_deps = false\npost_create_symlinks = []\npost_create_command = \"touch .hook-ran\"\n",
        )
        .unwrap();

        let cfg = AppConfig::default();
        let notes = run_post_create_hooks(&main_root, &new_wt, &cfg).unwrap();

        assert!(!new_wt.join("node_modules").exists());
        assert!(new_wt.join(".hook-ran").exists());
        assert!(notes.iter().any(|n| n.contains("post_create_command ok")));

        let _ = fs::remove_dir_all(&base);
    }
}
