use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum EnginePreference {
    #[default]
    V3,
    V2,
}

impl EnginePreference {
    pub fn as_cli_str(self) -> &'static str {
        match self {
            Self::V3 => "v3",
            Self::V2 => "v2",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Path or binary name for kiro-cli.
    pub kiro_bin: String,
    /// Preferred ACP engine ("v3" or "v2").
    pub engine: EnginePreference,
    /// Workspace trust passed to v3 ("trusted" or "untrusted").
    pub workspace_trust: String,
    /// Template for new worktree directories.
    /// Placeholders: {repo_parent}, {repo_name}, {slug}, {branch}
    pub worktree_template: String,
    /// Default base branch when creating a new worktree if not specified.
    pub default_base_branch: Option<String>,
    /// Automatically CoW-clone common dependency directories (`node_modules`, `vendor`, `Pods`)
    /// from the main worktree into newly created worktrees (APFS `cp -cRp` / Linux `--reflink=always`).
    pub auto_clone_deps: bool,
    /// Relative paths (files or directories) to CoW-clone into newly created worktrees.
    pub post_create_copies: Vec<String>,
    /// Files (relative to main worktree) to symlink into newly created worktrees if present.
    pub post_create_symlinks: Vec<String>,
    /// Optional shell command executed inside a newly created worktree.
    pub post_create_command: Option<String>,
    /// Optional external terminal command (`{cwd}` and `{branch}` placeholders).
    pub terminal_cmd: Vec<String>,
    /// Emit terminal bell / OSC 9 notification on background permission or turn completion.
    pub bell_on_attention: bool,
    /// Target UI refresh rate in milliseconds during streaming.
    pub tick_rate_ms: u64,
    /// Width of the left Worktrees sidebar in columns (resizable via mouse drag or Alt+[/]).
    pub sidebar_width: u16,
    /// Width of the right Inspector (Agents / Skills / MCP) sidebar in columns (resizable via mouse drag or Alt+-/=).
    pub inspector_width: u16,
    /// Percentage width of the left panel in Git view (resizable via mouse drag).
    pub git_split_pct: u16,
    /// Auto-approve all tools (`-a` in v2, `autopilot=on` in v3) when starting sessions.
    pub trust_all_tools: bool,
    /// Comma-separated trusted tool patterns (`--trust-tools` in v2).
    pub trust_tools: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            kiro_bin: "kiro-cli".to_string(),
            engine: EnginePreference::V3,
            workspace_trust: "trusted".to_string(),
            worktree_template: "{repo_parent}/{repo_name}.worktrees/{slug}".to_string(),
            default_base_branch: None,
            auto_clone_deps: true,
            post_create_copies: Vec::new(),
            post_create_symlinks: vec![
                ".env".to_string(),
                ".env.local".to_string(),
            ],
            post_create_command: None,
            terminal_cmd: Vec::new(),
            bell_on_attention: true,
            tick_rate_ms: 33,
            sidebar_width: 36,
            inspector_width: 44,
            git_split_pct: 36,
            trust_all_tools: false,
            trust_tools: None,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("kiro-code").join("config.toml");
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".config")
            .join("kiro-code")
            .join("config.toml")
    }

    pub fn data_dir() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("kiro-code");
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".local")
            .join("share")
            .join("kiro-code")
    }

    pub fn kiro_global_dir() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".kiro")
    }

    pub fn load(custom_path: Option<&Path>) -> Result<Self> {
        let path = custom_path
            .map(Path::to_path_buf)
            .unwrap_or_else(Self::config_path);
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("failed to read config at {}", path.display()))?;
        let cfg: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse config at {}", path.display()))?;
        Ok(cfg)
    }

    pub fn render_worktree_path(&self, main_repo_root: &Path, branch: &str) -> PathBuf {
        let repo_name = main_repo_root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("repo");
        let repo_parent = main_repo_root
            .parent()
            .unwrap_or(main_repo_root)
            .to_string_lossy();
        let slug = sanitize_branch_slug(branch);

        let rendered = self
            .worktree_template
            .replace("{repo_parent}", &repo_parent)
            .replace("{repo_name}", repo_name)
            .replace("{slug}", &slug)
            .replace("{branch}", branch);
        PathBuf::from(rendered)
    }

    /// Merges global worktree hook settings with an optional repo-local `.kiro-code.toml`.
    pub fn effective_hooks(&self, main_root: &Path) -> EffectiveHooksConfig {
        let repo = RepoHooksConfig::load(main_root);
        EffectiveHooksConfig {
            auto_clone_deps: repo
                .as_ref()
                .and_then(|r| r.auto_clone_deps)
                .unwrap_or(self.auto_clone_deps),
            post_create_copies: repo
                .as_ref()
                .and_then(|r| r.post_create_copies.clone())
                .unwrap_or_else(|| self.post_create_copies.clone()),
            post_create_symlinks: repo
                .as_ref()
                .and_then(|r| r.post_create_symlinks.clone())
                .unwrap_or_else(|| self.post_create_symlinks.clone()),
            post_create_command: repo
                .as_ref()
                .and_then(|r| r.post_create_command.clone())
                .or_else(|| self.post_create_command.clone()),
        }
    }
}

/// Optional per-repository worktree hook overrides loaded from `<repo_root>/.kiro-code.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RepoHooksConfig {
    pub auto_clone_deps: Option<bool>,
    pub post_create_copies: Option<Vec<String>>,
    pub post_create_symlinks: Option<Vec<String>>,
    pub post_create_command: Option<String>,
}

impl RepoHooksConfig {
    pub fn load(main_root: &Path) -> Option<Self> {
        let path = main_root.join(".kiro-code.toml");
        let raw = fs::read_to_string(&path).ok()?;
        match toml::from_str::<Self>(&raw) {
            Ok(cfg) => Some(cfg),
            Err(err) => {
                tracing::warn!("failed to parse {}: {err}", path.display());
                None
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct EffectiveHooksConfig {
    pub auto_clone_deps: bool,
    pub post_create_copies: Vec<String>,
    pub post_create_symlinks: Vec<String>,
    pub post_create_command: Option<String>,
}

pub fn sanitize_branch_slug(branch: &str) -> String {
    let mut out = String::with_capacity(branch.len());
    for ch in branch.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
            out.push(ch);
        } else if ch == '/' || ch == ' ' {
            if !out.ends_with('-') {
                out.push('-');
            }
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "worktree".to_string()
    } else {
        trimmed.to_string()
    }
}
