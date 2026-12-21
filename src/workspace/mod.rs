use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::worktree::git::WorktreeInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EnvKind {
    Branch,
    Worktree,
}

impl EnvKind {
    pub fn short_badge(self) -> &'static str {
        match self {
            Self::Branch => "br",
            Self::Worktree => "wt",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedChatTab {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedTermTab {
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvironmentEntry {
    pub id: String,
    pub name: String,
    pub kind: EnvKind,
    pub branch: String,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stash_label: Option<String>,
    #[serde(default)]
    pub chats: Vec<SavedChatTab>,
    #[serde(default)]
    pub active_chat_idx: usize,
    #[serde(default)]
    pub terms: Vec<SavedTermTab>,
    #[serde(default)]
    pub active_term_idx: usize,
}

impl EnvironmentEntry {
    pub fn new(id: String, name: String, kind: EnvKind, branch: String, path: PathBuf) -> Self {
        Self {
            id,
            name,
            kind,
            branch,
            path,
            stash_label: None,
            chats: vec![SavedChatTab {
                title: "Chat #1".to_string(),
                acp_session_id: None,
                agent: None,
                model: None,
                effort: None,
            }],
            active_chat_idx: 0,
            terms: Vec::new(),
            active_term_idx: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectEntry {
    pub id: String,
    pub name: String,
    pub root_path: PathBuf,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub environments: Vec<EnvironmentEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceManifest {
    pub version: u32,
    pub next_seq: u64,
    pub projects: Vec<ProjectEntry>,
    pub active_project_id: Option<String>,
    pub active_env_id: Option<String>,
    pub sidebar_width: Option<u16>,
    pub inspector_width: Option<u16>,
    pub git_split_pct: Option<u16>,
    pub show_sidebar: Option<bool>,
    pub show_inspector: Option<bool>,
}

impl Default for WorkspaceManifest {
    fn default() -> Self {
        Self {
            version: 1,
            next_seq: 1,
            projects: Vec::new(),
            active_project_id: None,
            active_env_id: None,
            sidebar_width: None,
            inspector_width: None,
            git_split_pct: None,
            show_sidebar: None,
            show_inspector: None,
        }
    }
}

impl WorkspaceManifest {
    pub fn state_path() -> PathBuf {
        AppConfig::data_dir().join("state.json")
    }

    pub fn load() -> Self {
        let path = Self::state_path();
        Self::load_from(&path).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read workspace state at {}", path.display()))?;
        let mut manifest: Self = serde_json::from_str(&raw)
            .with_context(|| format!("failed to parse workspace state at {}", path.display()))?;
        if manifest.next_seq == 0 {
            manifest.next_seq = 1;
        }
        Ok(manifest)
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::state_path();
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        let json = serde_json::to_string_pretty(self)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, format!("{json}\n"))
            .with_context(|| format!("failed to write temp state {}", tmp.display()))?;
        fs::rename(&tmp, path)
            .with_context(|| format!("failed to atomically replace {}", path.display()))?;
        Ok(())
    }

    pub fn alloc_id(&mut self, prefix: &str) -> String {
        let n = self.next_seq;
        self.next_seq += 1;
        format!("{prefix}_{n}")
    }

    pub fn ensure_project(&mut self, root_path: &Path, custom_name: Option<String>) -> usize {
        let canon = fs::canonicalize(root_path).unwrap_or_else(|_| root_path.to_path_buf());
        if let Some(idx) = self.projects.iter().position(|p| p.root_path == canon) {
            if let Some(name) = custom_name
                && !name.trim().is_empty()
            {
                self.projects[idx].name = name.trim().to_string();
            }
            return idx;
        }
        let default_name = canon
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
            .to_string();
        let name = custom_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(default_name);
        let id = self.alloc_id("proj");
        self.projects.push(ProjectEntry {
            id,
            name,
            root_path: canon,
            collapsed: false,
            environments: Vec::new(),
        });
        self.projects.len() - 1
    }

    /// Reconciles discovered `git worktree` entries into `projects[proj_idx].environments`.
    /// Keeps `branch` synced with the actual checked-out git branch (and updates `name` as well
    /// whenever the user hasn't set a custom display name, i.e. `name == old_branch`).
    /// Returns `true` if the manifest was modified.
    pub fn reconcile_worktrees(
        &mut self,
        proj_idx: usize,
        worktrees: &[WorktreeInfo],
        active_env_id: Option<&str>,
    ) -> bool {
        let Some(root_path) = self.projects.get(proj_idx).map(|p| p.root_path.clone()) else {
            return false;
        };
        let mut changed = false;

        // Ensure main repo has at least one `Branch` environment and sync its checked-out branch.
        if let Some(main_wt) = worktrees.iter().find(|w| w.is_main) {
            let main_branch = main_wt
                .branch
                .clone()
                .unwrap_or_else(|| "main".to_string());
            let branch_indices: Vec<usize> = self.projects[proj_idx]
                .environments
                .iter()
                .enumerate()
                .filter(|(_, e)| e.kind == EnvKind::Branch && e.path == root_path)
                .map(|(i, _)| i)
                .collect();
            if branch_indices.is_empty() {
                let id = self.alloc_id("env");
                self.projects[proj_idx].environments.insert(
                    0,
                    EnvironmentEntry::new(
                        id,
                        main_branch.clone(),
                        EnvKind::Branch,
                        main_branch,
                        root_path.clone(),
                    ),
                );
                changed = true;
            } else {
                // Only sync branch name when there's a single default Branch env (or none of the
                // other saved Branch envs already owns `main_branch` and we're updating the active one).
                let another_owns_branch = branch_indices.len() > 1
                    && branch_indices.iter().any(|&i| {
                        let e = &self.projects[proj_idx].environments[i];
                        e.branch == main_branch && Some(e.id.as_str()) != active_env_id
                    });
                let target_idx = if branch_indices.len() == 1 {
                    Some(branch_indices[0])
                } else if !another_owns_branch {
                    branch_indices
                        .iter()
                        .copied()
                        .find(|&i| Some(self.projects[proj_idx].environments[i].id.as_str()) == active_env_id)
                } else {
                    None
                };
                if let Some(ti) = target_idx {
                    let env = &mut self.projects[proj_idx].environments[ti];
                    if env.branch != main_branch {
                        if env.name == env.branch {
                            env.name = main_branch.clone();
                        }
                        env.branch = main_branch;
                        changed = true;
                    }
                }
            }
        } else if self.projects[proj_idx].environments.is_empty() {
            let id = self.alloc_id("env");
            self.projects[proj_idx].environments.push(EnvironmentEntry::new(
                id,
                "main".to_string(),
                EnvKind::Branch,
                "main".to_string(),
                root_path.clone(),
            ));
            changed = true;
        }

        // Add any linked git worktrees not yet tracked, and sync actual branch for existing ones.
        for wt in worktrees.iter().filter(|w| !w.is_main) {
            let branch = wt.branch.clone().unwrap_or_else(|| wt.display_name());
            if let Some(existing) = self.projects[proj_idx]
                .environments
                .iter_mut()
                .find(|e| e.kind == EnvKind::Worktree && e.path == wt.path)
            {
                if existing.branch != branch {
                    if existing.name == existing.branch {
                        existing.name = branch.clone();
                    }
                    existing.branch = branch;
                    changed = true;
                }
            } else {
                let name = wt
                    .branch
                    .clone()
                    .or_else(|| {
                        wt.path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| "worktree".to_string());
                let id = self.alloc_id("env");
                self.projects[proj_idx].environments.push(EnvironmentEntry::new(
                    id,
                    name,
                    EnvKind::Worktree,
                    branch,
                    wt.path.clone(),
                ));
                changed = true;
            }
        }

        changed
    }

    pub fn find_env_by_id(&self, env_id: &str) -> Option<(usize, usize)> {
        for (pi, p) in self.projects.iter().enumerate() {
            if let Some(ei) = p.environments.iter().position(|e| e.id == env_id) {
                return Some((pi, ei));
            }
        }
        None
    }

    pub fn find_env_by_path(&self, proj_idx: usize, path: &Path) -> Option<usize> {
        let p = self.projects.get(proj_idx)?;
        p.environments.iter().position(|e| e.path == path)
    }
}

/// Converts a human task name (including Cyrillic or spaces) into a safe git branch slug.
pub fn slugify_env_to_branch(name: &str) -> String {
    let mut out = String::new();
    for ch in name.trim().chars() {
        let mapped = match ch.to_lowercase().next().unwrap_or(ch) {
            'а' => "a", 'б' => "b", 'в' => "v", 'г' => "h", 'ґ' => "g",
            'д' => "d", 'е' => "e", 'є' => "ye", 'ж' => "zh", 'з' => "z",
            'и' => "y", 'і' => "i", 'ї' => "yi", 'й' => "y", 'к' => "k",
            'л' => "l", 'м' => "m", 'н' => "n", 'о' => "o", 'п' => "p",
            'р' => "r", 'с' => "s", 'т' => "t", 'у' => "u", 'ф' => "f",
            'х' => "kh", 'ц' => "ts", 'ч' => "ch", 'ш' => "sh", 'щ' => "shch",
            'ь' | '\'' | '’' => "", 'ю' => "yu", 'я' => "ya",
            c if c.is_ascii_alphanumeric() => {
                out.push(c);
                continue;
            }
            '/' | '-' | '_' | ' ' | '.' => {
                if !out.ends_with('-') && !out.ends_with('/') && !out.is_empty() {
                    out.push('-');
                }
                continue;
            }
            _ => continue,
        };
        out.push_str(mapped);
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "feat/work".to_string()
    } else if trimmed.contains('/') {
        trimmed.to_string()
    } else {
        format!("feat/{trimmed}")
    }
}

/// Shortens paths under `$HOME` to `~/...` for readable display.
pub fn shorten_home_path(path: &Path) -> String {
    if let Some(home) = dirs::home_dir()
        && let Ok(rel) = path.strip_prefix(&home)
    {
        return format!("~/{}", rel.display());
    }
    path.display().to_string()
}

/// Scans common workspace directories and parents of `seed_paths` for local git repositories
/// (directories containing `.git`), stopping descent once a repo is found.
pub fn discover_local_git_repos(seed_paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for seed in seed_paths {
        if let Some(p) = seed.parent() {
            roots.push(p.to_path_buf());
            if let Some(gp) = p.parent() {
                roots.push(gp.to_path_buf());
            }
        }
    }
    if let Some(home) = dirs::home_dir() {
        for rel in [
            "Documents/workspace",
            "Documents/projects",
            "Documents/Projects",
            "workspace",
            "Workspace",
            "projects",
            "Projects",
            "dev",
            "code",
            "repos",
            "src",
        ] {
            let p = home.join(rel);
            if p.is_dir() {
                roots.push(p);
            }
        }
    }

    let mut seen_roots = std::collections::HashSet::new();
    let mut found: Vec<PathBuf> = Vec::new();
    let mut seen_repos = std::collections::HashSet::new();

    for root in roots {
        let canon = fs::canonicalize(&root).unwrap_or(root);
        // Never scan the entire home directory directly at depth 4.
        if dirs::home_dir()
            .and_then(|h| fs::canonicalize(h).ok())
            .map(|h| h == canon)
            .unwrap_or(false)
        {
            scan_git_repos_rec(&canon, 1, &mut seen_repos, &mut found, 200);
            continue;
        }
        if seen_roots.insert(canon.clone()) {
            scan_git_repos_rec(&canon, 3, &mut seen_repos, &mut found, 200);
        }
        if found.len() >= 200 {
            break;
        }
    }

    found.sort_by(|a, b| {
        let an = a
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        let bn = b
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        an.cmp(&bn).then_with(|| a.cmp(b))
    });
    found
}

fn scan_git_repos_rec(
    dir: &Path,
    depth: usize,
    seen: &mut std::collections::HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
    limit: usize,
) {
    if out.len() >= limit {
        return;
    }
    // Check if `dir` itself is a main git repository (`.git` directory; skip worktree `.git` files).
    let dot_git = dir.join(".git");
    if dot_git.is_dir() {
        let canon = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if seen.insert(canon.clone()) {
            out.push(canon);
        }
        return;
    }
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= limit {
            break;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.')
            || name_str.ends_with(".worktrees")
            || matches!(
                name_str.as_ref(),
                "node_modules"
                    | "target"
                    | "dist"
                    | "build"
                    | "vendor"
                    | "Pods"
                    | "Library"
                    | "Applications"
                    | "Movies"
                    | "Music"
                    | "Pictures"
                    | "Downloads"
                    | "__pycache__"
                    | "venv"
            )
        {
            continue;
        }
        scan_git_repos_rec(&entry.path(), depth - 1, seen, out, limit);
    }
}

/// Lists subdirectories matching a path prefix like `~/Doc` or `/Users/me/work/`.
/// Returns `(dir_name, full_path, is_git_repo)`.
pub fn list_subdirs_matching(query: &str) -> Vec<(String, PathBuf, bool)> {
    let trimmed = query.trim();
    if trimmed.is_empty() || !trimmed.contains('/') {
        return Vec::new();
    }
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(rest)
    } else if trimmed == "~" {
        dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
    } else {
        PathBuf::from(trimmed)
    };

    let (parent, prefix) = if trimmed.ends_with('/') {
        (expanded, String::new())
    } else {
        let p = expanded
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("/"));
        let pref = expanded
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        (p, pref)
    };

    let Ok(entries) = fs::read_dir(&parent) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') && !prefix.starts_with('.') {
            continue;
        }
        if !prefix.is_empty() && !name.to_lowercase().starts_with(&prefix) {
            continue;
        }
        let path = entry.path();
        let is_git = path.join(".git").exists();
        out.push((name, path, is_git));
    }
    out.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    out.truncate(20);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads_manifest_atomically() {
        let dir = std::env::temp_dir().join(format!("kiro_ws_test_{}", uuid::Uuid::new_v4()));
        let file = dir.join("state.json");

        let mut m = WorkspaceManifest::default();
        let pi = m.ensure_project(Path::new("/tmp/admin"), Some("адмінка".into()));
        let eid = m.alloc_id("env");
        let mut env = EnvironmentEntry::new(
            eid.clone(),
            "додавання продуктів".into(),
            EnvKind::Worktree,
            "feat/products".into(),
            PathBuf::from("/tmp/admin.worktrees/feat-products"),
        );
        env.chats[0].title = "API валідація".into();
        env.chats[0].acp_session_id = Some("sess_123".into());
        m.projects[pi].environments.push(env);
        m.active_env_id = Some(eid);
        m.sidebar_width = Some(30);

        m.save_to(&file).unwrap();
        let loaded = WorkspaceManifest::load_from(&file).unwrap();
        assert_eq!(loaded.projects.len(), 1);
        assert_eq!(loaded.projects[0].name, "адмінка");
        assert_eq!(loaded.projects[0].environments[0].name, "додавання продуктів");
        assert_eq!(
            loaded.projects[0].environments[0].chats[0].acp_session_id.as_deref(),
            Some("sess_123")
        );
        assert_eq!(loaded.sidebar_width, Some(30));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn slugifies_ukrainian_env_name_to_branch() {
        assert_eq!(
            slugify_env_to_branch("додавання продуктів"),
            "feat/dodavannyia-produktiv".replace("yia", "ya")
        );
    }
}
