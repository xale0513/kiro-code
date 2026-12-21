use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::Utc;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use tokio::sync::mpsc;
use unicode_width::UnicodeWidthStr;

use crate::acp::{SavedSessionSummary, SessionEvent};
use crate::commands::{
    BUILTIN_SLASH_SUGGESTIONS, LocalCommand, SlashParseResult, parse_slash_command,
};
use crate::config::AppConfig;
use crate::kiro_fs::cli_discovery::{CliCapabilities, discover_cli_capabilities};
use crate::kiro_fs::mcp::{
    toggle_mcp_server_disabled, toggle_mcp_tool_auto_approve, toggle_mcp_tool_disabled,
};
use crate::kiro_fs::scanner::KiroCatalog;
use crate::kiro_fs::watcher::KiroWatcher;
use crate::session::actor::RoutedSessionEvent;
use crate::session::manager::SessionManager;
use crate::session::state::{ChatItem, PermissionChoice, SessionStatus};
use crate::telemetry::{TelemetryStore, UsageRecord};
use crate::terminal::pty::PtyManager;
use crate::terminal::{emit_attention_bell, launch_external_terminal_cmd};
use crate::ui::modals::filter_picker_choices;
use crate::workspace::{
    EnvKind, EnvironmentEntry, ProjectEntry, SavedTermTab, WorkspaceManifest,
    discover_local_git_repos, list_subdirs_matching, shorten_home_path, slugify_env_to_branch,
};
use crate::worktree::diff::{
    load_branch_comparison_diff, load_commit_diff, load_working_file_diff,
};
use crate::worktree::git::{
    GitViewSnapshot, WorktreeInfo, checkout_branch, commit_staged, create_worktree,
    discover_repo_roots, list_tracked_files, list_worktrees, list_worktrees_fast,
    load_git_view_snapshot, read_status_v2, remove_worktree, stage_all, switch_branch_with_stash,
    toggle_stage_file,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusArea {
    Sidebar,
    ChatStream,
    Input,
    GitPane,
    TermPane,
    Inspector,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CenterTab {
    Chat,
    Git,
    Term,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GitSubTab {
    #[default]
    Changes,
    Branches,
    Commits,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    Agent,
    Skills,
    Mcp,
    HooksCredits,
    Log,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragTarget {
    LeftSidebar,
    RightInspector,
    GitSplit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpToolFilter {
    All,
    EnabledOnly,
    DisabledOnly,
}

impl McpToolFilter {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::EnabledOnly,
            Self::EnabledOnly => Self::DisabledOnly,
            Self::DisabledOnly => Self::All,
        }
    }
}

#[derive(Debug, Clone)]
pub struct McpToolRow {
    pub name: String,
    pub description: String,
    pub params: Vec<String>,
    pub server_disabled: bool,
    pub in_disabled_tools: bool,
    pub runtime_disabled: bool,
    pub effective_disabled: bool,
    pub auto_approved: bool,
    pub used_count: usize,
}

#[derive(Debug, Clone)]
pub struct PickerChoice {
    pub value: String,
    pub name: String,
    pub badge: String,
    pub description: String,
    pub is_current: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarRow {
    ProjectHeader { project_idx: usize },
    EnvItem { project_idx: usize, env_idx: usize },
}

#[derive(Debug, Clone)]
pub enum ContextMenuAction {
    OpenProject(usize),
    NewEnvForProject(usize),
    RenameProject(usize),
    RemoveProject { project_idx: usize, return_to_picker: bool },
    SwitchEnv(usize, usize),
    NewChatTabForEnv { env_id: String },
    OpenTermForEnv { project_idx: usize, env_idx: usize },
    RenameEnv(usize, usize),
    RemoveEnv(usize, usize),
    RenameChatTab { env_id: String, chat_id: u64 },
    CloseChatTab { env_id: String, chat_id: u64 },
    NewChatTab { env_id: String },
    RenameTermTab { env_id: String, term_id: u64 },
    CloseTermTab { env_id: String, term_id: u64 },
    NewTermTab { env_id: String },
}

#[derive(Debug, Clone)]
pub struct ContextMenuItem {
    pub label: String,
    pub danger: bool,
    pub action: ContextMenuAction,
}

#[derive(Debug, Clone)]
pub struct ContextMenuState {
    pub x: u16,
    pub y: u16,
    pub title: String,
    pub items: Vec<ContextMenuItem>,
    pub cursor: usize,
}

#[derive(Debug, Clone)]
pub enum RenameTarget {
    Project(usize),
    Environment(usize, usize),
    ChatTab { env_id: String, chat_id: u64 },
    TermTab { env_id: String, term_id: u64 },
}

#[derive(Debug, Clone)]
pub enum ProjectPickerItem {
    Saved {
        project_idx: usize,
        name: String,
        path: PathBuf,
        env_count: usize,
        is_active: bool,
    },
    Discovered {
        name: String,
        path: PathBuf,
    },
    BrowseDir {
        name: String,
        path: PathBuf,
        is_git: bool,
    },
    OpenFinderDialog,
    AddCustomPath {
        path: String,
    },
}

#[derive(Debug, Clone)]
pub enum ModalState {
    ProjectPicker {
        query: String,
        cursor: usize,
    },
    NewEnvironment {
        project_idx: usize,
        project_name: String,
        name: String,
        branch: String,
        is_worktree: bool,
        open_term: bool,
        field: usize, // 0=name, 1=branch, 2=mode
    },
    RenameItem {
        target: RenameTarget,
        label: String,
        value: String,
    },
    WorktreePalette {
        query: String,
        cursor: usize,
        open_term: bool,
    },
    ConfirmDeleteWorktree {
        path: PathBuf,
        branch_label: String,
        is_dirty: bool,
    },
    ConfirmRemoveProject {
        project_idx: usize,
        project_name: String,
        root_path: PathBuf,
        env_count: usize,
        return_to_picker: bool,
    },
    CommitStaged {
        message: String,
    },
    SearchablePicker {
        title: String,
        config_id: Option<String>, // None => agent/mode switch
        query: String,
        choices: Vec<PickerChoice>,
        cursor: usize,
    },
    ResumePicker {
        sessions: Vec<SavedSessionSummary>,
        cursor: usize,
    },
    McpToolsBrowser {
        server_name: String,
        query: String,
        filter: McpToolFilter,
        cursor: usize,
    },
    FileViewer {
        title: String,
        content: String,
        scroll: u16,
    },
    Help {
        scroll: u16,
    },
}

pub enum BgEvent {
    WorktreesUpdated(Vec<WorktreeInfo>),
    CatalogUpdated(PathBuf, KiroCatalog),
    WorkspaceFilesUpdated(PathBuf, Vec<String>),
    CliCommandOutput {
        title: String,
        output: String,
        refresh_catalog: bool,
        refresh_cli: bool,
    },
    CliCapabilitiesUpdated(CliCapabilities),
    LocalReposDiscovered(Vec<PathBuf>),
    FolderPicked(PathBuf),
    GitSnapshotUpdated {
        worktree: PathBuf,
        snapshot: GitViewSnapshot,
    },
    GitDiffUpdated {
        req_seq: u64,
        title: String,
        diff: String,
    },
}

#[derive(Clone)]
pub struct SlashEntry {
    pub cmd: String,
    pub execute_on_enter: bool,
    pub desc: String,
    pub badge: &'static str,
}

pub struct InputEditor {
    lines: Vec<String>,
    row: usize,
    byte_col: usize,
    history: Vec<String>,
    history_idx: Option<usize>,
}

impl InputEditor {
    pub fn new() -> Self {
        Self {
            lines: vec![String::new()],
            row: 0,
            byte_col: 0,
            history: Vec::new(),
            history_idx: None,
        }
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty()
    }

    pub fn set_text(&mut self, text: String) {
        self.lines = if text.is_empty() {
            vec![String::new()]
        } else {
            text.split('\n').map(str::to_string).collect()
        };
        self.row = self.lines.len().saturating_sub(1);
        self.byte_col = self.lines[self.row].len();
    }

    pub fn insert_str(&mut self, s: &str) {
        let normalized = s.replace("\r\n", "\n").replace('\r', "\n");
        for (i, part) in normalized.split('\n').enumerate() {
            if i > 0 {
                self.insert_newline();
            }
            if !part.is_empty() {
                let line = &mut self.lines[self.row];
                let idx = self.byte_col.min(line.len());
                line.insert_str(idx, part);
                self.byte_col = idx + part.len();
            }
        }
    }

    pub fn take_and_record(&mut self) -> String {
        let out = self.text();
        if !out.trim().is_empty() {
            self.history.push(out.clone());
        }
        self.history_idx = None;
        self.lines = vec![String::new()];
        self.row = 0;
        self.byte_col = 0;
        out
    }

    pub fn cursor_row_col(&self) -> (usize, usize) {
        let line = &self.lines[self.row];
        let safe_byte = self.byte_col.min(line.len());
        let prefix = &line[..safe_byte];
        (self.row, prefix.width())
    }

    pub fn insert_char(&mut self, ch: char) {
        let line = &mut self.lines[self.row];
        let idx = self.byte_col.min(line.len());
        line.insert(idx, ch);
        self.byte_col = idx + ch.len_utf8();
    }

    pub fn insert_newline(&mut self) {
        let idx = self.byte_col.min(self.lines[self.row].len());
        let rest = self.lines[self.row].split_off(idx);
        self.row += 1;
        self.lines.insert(self.row, rest);
        self.byte_col = 0;
    }

    pub fn backspace(&mut self) {
        if self.byte_col > 0 {
            let line = &mut self.lines[self.row];
            let prev = line[..self.byte_col]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0);
            line.drain(prev..self.byte_col);
            self.byte_col = prev;
        } else if self.row > 0 {
            let cur = self.lines.remove(self.row);
            self.row -= 1;
            self.byte_col = self.lines[self.row].len();
            self.lines[self.row].push_str(&cur);
        }
    }

    pub fn delete_forward(&mut self) {
        let line_len = self.lines[self.row].len();
        if self.byte_col < line_len {
            let line = &mut self.lines[self.row];
            let next = line[self.byte_col..]
                .char_indices()
                .nth(1)
                .map(|(i, _)| self.byte_col + i)
                .unwrap_or(line.len());
            line.drain(self.byte_col..next);
        } else if self.row + 1 < self.lines.len() {
            let next_line = self.lines.remove(self.row + 1);
            self.lines[self.row].push_str(&next_line);
        }
    }

    pub fn move_left(&mut self) {
        if self.byte_col > 0 {
            let line = &self.lines[self.row];
            self.byte_col = line[..self.byte_col]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0);
        } else if self.row > 0 {
            self.row -= 1;
            self.byte_col = self.lines[self.row].len();
        }
    }

    pub fn move_right(&mut self) {
        let line = &self.lines[self.row];
        if self.byte_col < line.len() {
            self.byte_col = line[self.byte_col..]
                .char_indices()
                .nth(1)
                .map(|(i, _)| self.byte_col + i)
                .unwrap_or(line.len());
        } else if self.row + 1 < self.lines.len() {
            self.row += 1;
            self.byte_col = 0;
        }
    }

    pub fn move_home(&mut self) {
        self.byte_col = 0;
    }

    pub fn move_end(&mut self) {
        self.byte_col = self.lines[self.row].len();
    }

    pub fn clear_line(&mut self) {
        self.lines[self.row].clear();
        self.byte_col = 0;
    }

    pub fn history_up(&mut self) {
        if self.row > 0 {
            self.row -= 1;
            self.byte_col = self.byte_col.min(self.lines[self.row].len());
            return;
        }
        if self.history.is_empty() {
            return;
        }
        let next = match self.history_idx {
            None => self.history.len() - 1,
            Some(i) => i.saturating_sub(1),
        };
        self.history_idx = Some(next);
        self.set_text(self.history[next].clone());
    }

    pub fn history_down(&mut self) {
        if self.row + 1 < self.lines.len() {
            self.row += 1;
            self.byte_col = self.byte_col.min(self.lines[self.row].len());
            return;
        }
        if let Some(i) = self.history_idx {
            if i + 1 < self.history.len() {
                self.history_idx = Some(i + 1);
                self.set_text(self.history[i + 1].clone());
            } else {
                self.history_idx = None;
                self.set_text(String::new());
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextSelection {
    pub bounds: Rect,
    pub anchor: (u16, u16),
    pub end: (u16, u16),
    pub active: bool,
}

impl TextSelection {
    pub fn ordered(&self) -> ((u16, u16), (u16, u16)) {
        if (self.anchor.1, self.anchor.0) <= (self.end.1, self.end.0) {
            (self.anchor, self.end)
        } else {
            (self.end, self.anchor)
        }
    }

    pub fn is_non_empty(&self) -> bool {
        self.anchor != self.end
    }

    pub fn clamp_point(bounds: Rect, col: u16, row: u16) -> (u16, u16) {
        let max_x = bounds.x.saturating_add(bounds.width.saturating_sub(1));
        let max_y = bounds.y.saturating_add(bounds.height.saturating_sub(1));
        (col.clamp(bounds.x, max_x), row.clamp(bounds.y, max_y))
    }

    pub fn contains(&self, col: u16, row: u16) -> bool {
        if col < self.bounds.x
            || col >= self.bounds.x.saturating_add(self.bounds.width)
            || row < self.bounds.y
            || row >= self.bounds.y.saturating_add(self.bounds.height)
        {
            return false;
        }
        let ((sc, sr), (ec, er)) = self.ordered();
        if row < sr || row > er {
            return false;
        }
        if sr == er {
            col >= sc && col <= ec
        } else if row == sr {
            col >= sc
        } else if row == er {
            col <= ec
        } else {
            true
        }
    }
}

#[derive(Default, Clone)]
pub struct LayoutHitMap {
    pub top_project_btn: Option<Rect>,
    pub top_tabs: Vec<(Rect, CenterTab)>,
    pub sidebar: Option<Rect>,
    pub sidebar_search_box: Option<Rect>,
    pub sidebar_search_clear_btn: Option<Rect>,
    pub sidebar_list: Option<Rect>,
    pub sidebar_rows: Vec<(Rect, SidebarRow)>,
    pub sidebar_add_project_btn: Option<Rect>,
    pub sidebar_add_env_btn: Option<Rect>,
    pub sidebar_resize_col: Option<u16>,
    pub chat_tabs: Vec<(Rect, u64)>,
    pub chat_close_btns: Vec<(Rect, u64)>,
    pub chat_new_btn: Option<Rect>,
    pub chat_transcript: Option<Rect>,
    pub chat_jump_bottom_btn: Option<Rect>,
    pub permission_card: Option<Rect>,
    pub input_box: Option<Rect>,
    pub slash_popup: Option<Rect>,
    pub git_pane_area: Option<Rect>,
    pub git_split_col: Option<u16>,
    pub git_subtabs: Vec<(Rect, GitSubTab)>,
    pub git_list: Option<Rect>,
    pub git_diff: Option<Rect>,
    pub term_pane: Option<Rect>,
    pub term_inner: Option<Rect>,
    pub term_tabs: Vec<(Rect, u64)>,
    pub term_close_btns: Vec<(Rect, u64)>,
    pub term_new_btn: Option<Rect>,
    pub inspector: Option<Rect>,
    pub inspector_resize_col: Option<u16>,
    pub inspector_tabs: Vec<(Rect, InspectorTab)>,
    pub inspector_body: Option<Rect>,
    pub modal: Option<Rect>,
    pub modal_list: Option<Rect>,
    pub mcp_filter_tabs: Vec<(Rect, McpToolFilter)>,
    pub context_menu: Option<Rect>,
    pub context_menu_items: Vec<(Rect, usize)>,
}

impl LayoutHitMap {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

fn rect_contains(opt: Option<Rect>, col: u16, row: u16) -> bool {
    opt.map(|r| {
        col >= r.x
            && col < r.x.saturating_add(r.width)
            && row >= r.y
            && row < r.y.saturating_add(r.height)
    })
    .unwrap_or(false)
}

#[derive(Default)]
pub struct GitViewState {
    pub sub_tab: GitSubTab,
    pub cursor: usize,
    pub snapshot: GitViewSnapshot,
    pub current_diff: String,
    pub diff_title: String,
    pub diff_scroll: usize,
    pub diff_max_scroll: usize,
    pub diff_focused: bool,
    pub req_seq: u64,
}

pub struct AgentInspectorEntry {
    pub label: String,
    pub badge: String,
    pub detail: String,
    pub is_active: bool,
    pub action: AgentEntryAction,
}

pub enum AgentEntryAction {
    SwitchMode(String),
    PickConfigOption {
        config_id: String,
        title: String,
        choices: Vec<PickerChoice>,
    },
    SwitchAndViewFile {
        agent_name: String,
        path: PathBuf,
    },
}

pub struct SkillInspectorEntry {
    pub title: String,
    pub badge: String,
    pub subtitle: String,
    pub matched: bool,
    pub is_runtime: bool,
    pub path: Option<PathBuf>,
}

pub struct MergedMcpRow {
    pub name: String,
    pub scope: String,
    pub status: String,
    pub disabled: bool,
    pub tool_count: usize,
    pub enabled_tools: usize,
    pub disabled_tools: usize,
    pub transport: String,
    pub error: Option<String>,
    pub used_count: usize,
    pub source_path: Option<PathBuf>,
}

pub struct App {
    pub config: AppConfig,
    pub manifest: WorkspaceManifest,
    pub active_project_id: Option<String>,
    pub active_env_id: Option<String>,
    pub main_repo_root: PathBuf,
    pub worktrees: Vec<WorktreeInfo>,
    pub active_worktree_idx: usize,
    pub sidebar_cursor: usize,
    pub focus: FocusArea,
    pub center_tab: CenterTab,
    pub inspector_tab: InspectorTab,
    pub inspector_cursor: usize,
    pub show_sidebar: bool,
    pub show_inspector: bool,
    pub sidebar_width: u16,
    pub inspector_width: u16,
    pub git_split_pct: u16,
    pub drag_target: Option<DragTarget>,
    pub hover_resize: Option<DragTarget>,
    pub sidebar_filter: String,
    pub sidebar_filter_active: bool,
    pub selection: Option<TextSelection>,
    pub pending_copy_selection: bool,
    pub pending_copy_text: Option<String>,
    pub mouse_capture_enabled: bool,
    pub last_term_width: u16,
    pub workspace_files: Vec<String>,
    pub discovered_repos: Vec<PathBuf>,
    pub repos_scan_inflight: bool,
    pub input: InputEditor,
    pub slash_selected_idx: usize,
    pub perm_cursor: usize,
    pub sessions: SessionManager,
    pub ptys: PtyManager,
    pub catalog: KiroCatalog,
    pub cli_caps: CliCapabilities,
    pub telemetry: TelemetryStore,
    pub git_view: GitViewState,
    pub modal: Option<ModalState>,
    pub context_menu: Option<ContextMenuState>,
    pub should_quit: bool,
    pub pending_suspend_shell: Option<PathBuf>,
    pub tick_count: u64,
    pub hit_map: LayoutHitMap,
    toast: Option<(String, bool, Instant)>,
    watcher: Option<KiroWatcher>,
    bg_tx: mpsc::UnboundedSender<BgEvent>,
    wt_refresh_inflight: Arc<AtomicBool>,
    cli_refresh_inflight: Arc<AtomicBool>,
}

impl App {
    pub fn new(
        start_dir: &Path,
        config: AppConfig,
        session_ev_tx: mpsc::UnboundedSender<RoutedSessionEvent>,
        pty_dirty_tx: mpsc::UnboundedSender<()>,
        fs_dirty_tx: mpsc::UnboundedSender<()>,
        bg_tx: mpsc::UnboundedSender<BgEvent>,
    ) -> anyhow::Result<Self> {
        let (main_repo_root, current_wt) = discover_repo_roots(start_dir)?;
        let worktrees = list_worktrees_fast(&main_repo_root)?;

        // Load persistent multi-project workspace manifest (`~/.local/share/kiro-code/state.json`)
        let mut manifest = WorkspaceManifest::load();
        let proj_idx = manifest.ensure_project(&main_repo_root, None);
        manifest.reconcile_worktrees(proj_idx, &worktrees, manifest.active_env_id.clone().as_deref());

        let initial_env_idx = manifest
            .active_env_id
            .as_deref()
            .and_then(|eid| manifest.find_env_by_id(eid))
            .filter(|(pi, _)| *pi == proj_idx)
            .map(|(_, ei)| ei)
            .or_else(|| manifest.find_env_by_path(proj_idx, &current_wt))
            .unwrap_or(0);

        let active_proj_id = manifest.projects[proj_idx].id.clone();
        let active_env = manifest.projects[proj_idx].environments[initial_env_idx].clone();
        let active_env_id = active_env.id.clone();
        let active_path = active_env.path.clone();

        manifest.active_project_id = Some(active_proj_id.clone());
        manifest.active_env_id = Some(active_env_id.clone());

        let active_idx = worktrees
            .iter()
            .position(|w| w.path == active_path)
            .unwrap_or(0);

        let telemetry = TelemetryStore::load(&main_repo_root);
        let mut sessions = SessionManager::new(session_ev_tx);
        let mut ptys = PtyManager::new(pty_dirty_tx);

        // Lazily hydrate saved chat & terminal tab placeholders for all saved environments (0 processes spawned!)
        for p in &manifest.projects {
            for e in &p.environments {
                sessions.hydrate_env_tabs(e, config.engine);
                let term_titles: Vec<String> = e.terms.iter().map(|t| t.title.clone()).collect();
                ptys.hydrate_env_tab_placeholders(&e.id, &term_titles, e.active_term_idx);
            }
        }

        let watcher = KiroWatcher::start(&active_path, fs_dirty_tx);
        let show_sidebar = manifest
            .show_sidebar
            .unwrap_or(true);
        let show_inspector = manifest.show_inspector.unwrap_or(false);
        let sidebar_width = manifest
            .sidebar_width
            .unwrap_or(config.sidebar_width)
            .clamp(18, 80);
        let inspector_width = manifest
            .inspector_width
            .unwrap_or(config.inspector_width)
            .clamp(28, 80);
        let git_split_pct = manifest
            .git_split_pct
            .unwrap_or(config.git_split_pct)
            .clamp(20, 75);

        let _ = manifest.save();

        let mut app = Self {
            config,
            manifest,
            active_project_id: Some(active_proj_id),
            active_env_id: Some(active_env_id.clone()),
            main_repo_root,
            worktrees,
            active_worktree_idx: active_idx,
            sidebar_cursor: 1,
            focus: FocusArea::Input,
            center_tab: CenterTab::Chat,
            inspector_tab: InspectorTab::Mcp,
            inspector_cursor: 0,
            show_sidebar,
            show_inspector,
            sidebar_width,
            inspector_width,
            git_split_pct,
            drag_target: None,
            hover_resize: None,
            sidebar_filter: String::new(),
            sidebar_filter_active: false,
            selection: None,
            pending_copy_selection: false,
            pending_copy_text: None,
            mouse_capture_enabled: true,
            last_term_width: 120,
            workspace_files: Vec::new(),
            discovered_repos: Vec::new(),
            repos_scan_inflight: false,
            input: InputEditor::new(),
            slash_selected_idx: 0,
            perm_cursor: 0,
            sessions,
            ptys,
            catalog: KiroCatalog::default(),
            cli_caps: CliCapabilities::load_cached().unwrap_or_default(),
            telemetry,
            git_view: GitViewState::default(),
            modal: None,
            context_menu: None,
            should_quit: false,
            pending_suspend_shell: None,
            tick_count: 0,
            hit_map: LayoutHitMap::default(),
            toast: None,
            watcher,
            bg_tx,
            wt_refresh_inflight: Arc::new(AtomicBool::new(false)),
            cli_refresh_inflight: Arc::new(AtomicBool::new(false)),
        };

        app.sessions.start_or_ensure_actor(
            &active_env_id,
            &active_path,
            &app.config,
            None,
            None,
            None,
        );
        app.spawn_worktrees_refresh();
        app.spawn_catalog_refresh(&active_path);
        app.spawn_workspace_files_refresh(&active_path);
        app.spawn_cli_discovery(false);
        Ok(app)
    }

    pub fn active_project_idx(&self) -> Option<usize> {
        let pid = self.active_project_id.as_deref()?;
        self.manifest.projects.iter().position(|p| p.id == pid)
    }

    pub fn active_project(&self) -> Option<&ProjectEntry> {
        self.active_project_idx()
            .and_then(|i| self.manifest.projects.get(i))
    }

    pub fn active_env_indices(&self) -> Option<(usize, usize)> {
        let eid = self.active_env_id.as_deref()?;
        self.manifest.find_env_by_id(eid)
    }

    pub fn active_env(&self) -> Option<&EnvironmentEntry> {
        let (pi, ei) = self.active_env_indices()?;
        self.manifest.projects.get(pi)?.environments.get(ei)
    }

    pub fn active_env_path(&self) -> Option<PathBuf> {
        self.active_env()
            .map(|e| e.path.clone())
            .or_else(|| self.active_worktree().map(|w| w.path.clone()))
    }

    pub fn active_env_ctx(&self) -> Option<(String, PathBuf)> {
        let e = self.active_env()?;
        Some((e.id.clone(), e.path.clone()))
    }

    pub fn sidebar_rows(&self) -> Vec<SidebarRow> {
        let q = self.sidebar_filter.trim().to_lowercase();
        let mut rows = Vec::new();
        for (pi, p) in self.manifest.projects.iter().enumerate() {
            if q.is_empty() {
                rows.push(SidebarRow::ProjectHeader { project_idx: pi });
                if !p.collapsed {
                    for ei in 0..p.environments.len() {
                        rows.push(SidebarRow::EnvItem {
                            project_idx: pi,
                            env_idx: ei,
                        });
                    }
                }
            } else {
                let proj_matches = p.name.to_lowercase().contains(&q);
                let matching_envs: Vec<usize> = p
                    .environments
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| {
                        proj_matches
                            || e.name.to_lowercase().contains(&q)
                            || e.branch.to_lowercase().contains(&q)
                            || e.path.to_string_lossy().to_lowercase().contains(&q)
                    })
                    .map(|(ei, _)| ei)
                    .collect();
                if proj_matches || !matching_envs.is_empty() {
                    rows.push(SidebarRow::ProjectHeader { project_idx: pi });
                    for ei in matching_envs {
                        rows.push(SidebarRow::EnvItem {
                            project_idx: pi,
                            env_idx: ei,
                        });
                    }
                }
            }
        }
        rows
    }

    pub fn save_workspace_state(&mut self) {
        for p in &mut self.manifest.projects {
            for e in &mut p.environments {
                if self.sessions.env_tabs.contains_key(&e.id) {
                    let (chats, active_chat_idx) = self.sessions.export_env_tabs(&e.id);
                    if !chats.is_empty() {
                        e.chats = chats;
                        e.active_chat_idx = active_chat_idx;
                    }
                }
                if self.ptys.env_tabs.contains_key(&e.id) {
                    let (titles, active_term_idx) = self.ptys.export_env_tabs(&e.id);
                    e.terms = titles
                        .into_iter()
                        .map(|title| SavedTermTab { title })
                        .collect();
                    e.active_term_idx = active_term_idx;
                }
            }
        }
        self.manifest.active_project_id = self.active_project_id.clone();
        self.manifest.active_env_id = self.active_env_id.clone();
        self.manifest.sidebar_width = Some(self.sidebar_width);
        self.manifest.inspector_width = Some(self.inspector_width);
        self.manifest.git_split_pct = Some(self.git_split_pct);
        self.manifest.show_sidebar = Some(self.show_sidebar);
        self.manifest.show_inspector = Some(self.show_inspector);
        let _ = self.manifest.save();
    }

    pub fn switch_to_env(&mut self, project_idx: usize, env_idx: usize, auto_start: bool) {
        let Some(target_proj) = self.manifest.projects.get(project_idx).cloned() else {
            return;
        };
        let Some(target_env) = target_proj.environments.get(env_idx).cloned() else {
            return;
        };

        // If switching between two `Branch`-mode environments in the same project,
        // safely `git checkout` (with auto-stash of dirty files!).
        if target_env.kind == EnvKind::Branch
            && let Some((prev_pi, prev_ei)) = self.active_env_indices()
            && prev_pi == project_idx
            && prev_ei != env_idx
            && let Some(prev_env) = self.manifest.projects[prev_pi].environments.get(prev_ei).cloned()
            && prev_env.kind == EnvKind::Branch
            && prev_env.branch != target_env.branch
        {
            match switch_branch_with_stash(
                &target_proj.root_path,
                &target_env.branch,
                &prev_env.name,
                false,
                target_env.stash_label.as_deref(),
            ) {
                Ok((saved_stash, popped)) => {
                    if let Some(pe) = self.manifest.projects[prev_pi].environments.get_mut(prev_ei) {
                        pe.stash_label = saved_stash.clone();
                    }
                    if popped
                        && let Some(te) =
                            self.manifest.projects[project_idx].environments.get_mut(env_idx)
                    {
                        te.stash_label = None;
                    }
                    if saved_stash.is_some() {
                        self.set_toast(
                            format!(
                                "Auto-stashed `{}` → checked out `{}`",
                                prev_env.name, target_env.branch
                            ),
                            false,
                        );
                    }
                }
                Err(err) => {
                    self.set_toast(format!("{err:#}"), true);
                    return;
                }
            }
        }

        let switched_project = self.active_project_id.as_deref() != Some(target_proj.id.as_str());
        self.active_project_id = Some(target_proj.id.clone());
        self.active_env_id = Some(target_env.id.clone());
        self.main_repo_root = target_proj.root_path.clone();

        if switched_project {
            self.telemetry = TelemetryStore::load(&self.main_repo_root);
            if let Ok(fast) = list_worktrees_fast(&self.main_repo_root) {
                self.worktrees = fast;
            }
            self.spawn_worktrees_refresh();
        }

        if let Some(wt_idx) = self.worktrees.iter().position(|w| w.path == target_env.path) {
            self.active_worktree_idx = wt_idx;
        }

        // Sync sidebar cursor to the target row
        if let Some(row_pos) = self.sidebar_rows().iter().position(|r| {
            matches!(
                r,
                SidebarRow::EnvItem {
                    project_idx: pi,
                    env_idx: ei
                } if *pi == project_idx && *ei == env_idx
            )
        }) {
            self.sidebar_cursor = row_pos;
        }

        self.sessions.hydrate_env_tabs(&target_env, self.config.engine);
        let term_titles: Vec<String> = target_env.terms.iter().map(|t| t.title.clone()).collect();
        self.ptys.hydrate_env_tab_placeholders(
            &target_env.id,
            &term_titles,
            target_env.active_term_idx,
        );

        let active_chat_id = self.sessions.ensure_default_tab(
            &target_env.id,
            &target_env.path,
            self.config.engine,
        );
        if let Some(st) = self.sessions.get_state_by_id_mut(active_chat_id) {
            st.unread_attention = false;
        }
        if auto_start {
            self.sessions.start_or_ensure_actor(
                &target_env.id,
                &target_env.path,
                &self.config,
                None,
                None,
                None,
            );
        }

        self.spawn_catalog_refresh(&target_env.path);
        self.spawn_workspace_files_refresh(&target_env.path);
        if let Some(w) = &mut self.watcher {
            w.watch_worktree(&target_env.path);
        }
        if self.center_tab == CenterTab::Git {
            self.spawn_git_view_refresh();
        }
        self.save_workspace_state();
    }

    pub fn open_project_picker(&mut self) {
        self.modal = Some(ModalState::ProjectPicker {
            query: String::new(),
            cursor: 0,
        });
        if !self.repos_scan_inflight {
            self.repos_scan_inflight = true;
            let mut seeds: Vec<PathBuf> = self
                .manifest
                .projects
                .iter()
                .map(|p| p.root_path.clone())
                .collect();
            seeds.push(self.main_repo_root.clone());
            let tx = self.bg_tx.clone();
            tokio::task::spawn_blocking(move || {
                let repos = discover_local_git_repos(&seeds);
                let _ = tx.send(BgEvent::LocalReposDiscovered(repos));
            });
        }
    }

    pub fn spawn_folder_picker_dialog(&mut self) {
        #[cfg(target_os = "macos")]
        {
            let tx = self.bg_tx.clone();
            self.set_toast("Opening macOS folder picker…", false);
            tokio::spawn(async move {
                let out = tokio::process::Command::new("osascript")
                    .args([
                        "-e",
                        "POSIX path of (choose folder with prompt \"Select Git Project\")",
                    ])
                    .output()
                    .await;
                if let Ok(o) = out
                    && o.status.success()
                {
                    let raw = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    if !raw.is_empty() {
                        let _ = tx.send(BgEvent::FolderPicked(PathBuf::from(raw)));
                    }
                }
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.set_toast("Type a path like ~/projects/ to browse folders", false);
        }
    }

    pub fn filtered_project_picker_items(&self, query: &str) -> Vec<ProjectPickerItem> {
        let q = query.trim();
        let ql = q.to_lowercase();
        let mut out = Vec::new();
        let active_pi = self.active_project_idx();

        // 1. Saved projects first
        for (pi, p) in self.manifest.projects.iter().enumerate() {
            let short = shorten_home_path(&p.root_path);
            let matches = ql.is_empty()
                || p.name.to_lowercase().contains(&ql)
                || short.to_lowercase().contains(&ql)
                || p.root_path.to_string_lossy().to_lowercase().contains(&ql);
            if matches {
                out.push(ProjectPickerItem::Saved {
                    project_idx: pi,
                    name: p.name.clone(),
                    path: p.root_path.clone(),
                    env_count: p.environments.len(),
                    is_active: active_pi == Some(pi),
                });
            }
        }

        // 2. Live folder browsing when user types a path containing `/`
        if q.contains('/') {
            for (name, path, is_git) in list_subdirs_matching(q) {
                let already_saved = self.manifest.projects.iter().any(|p| p.root_path == path);
                if !already_saved {
                    out.push(ProjectPickerItem::BrowseDir { name, path, is_git });
                }
            }
            if !q.is_empty() {
                out.push(ProjectPickerItem::AddCustomPath {
                    path: q.to_string(),
                });
            }
            return out;
        }

        // 3. Auto-discovered local git repositories
        for repo in &self.discovered_repos {
            let canon = fs::canonicalize(repo).unwrap_or_else(|_| repo.clone());
            if self.manifest.projects.iter().any(|p| {
                fs::canonicalize(&p.root_path).unwrap_or_else(|_| p.root_path.clone()) == canon
            }) {
                continue;
            }
            let name = repo
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("repo")
                .to_string();
            let short = shorten_home_path(repo);
            let matches = ql.is_empty()
                || name.to_lowercase().contains(&ql)
                || short.to_lowercase().contains(&ql);
            if matches {
                out.push(ProjectPickerItem::Discovered {
                    name,
                    path: repo.clone(),
                });
            }
        }

        // 4. Native Finder folder picker on macOS
        if cfg!(target_os = "macos") && (ql.is_empty() || "browse finder folder".contains(&ql)) {
            out.push(ProjectPickerItem::OpenFinderDialog);
        }

        out
    }

    /// Activates a selected item in `ProjectPicker`. Returns `true` if the modal should close.
    fn activate_project_picker_item(&mut self, item: ProjectPickerItem) -> bool {
        match item {
            ProjectPickerItem::Saved {
                project_idx, name, ..
            } => {
                if let Some(p) = self.manifest.projects.get_mut(project_idx) {
                    p.collapsed = false;
                }
                self.show_sidebar = true;
                self.switch_to_env(project_idx, 0, true);
                self.set_toast(format!("Switched to project `{name}`"), false);
                true
            }
            ProjectPickerItem::Discovered { path, .. } => {
                self.add_project_path(&path.to_string_lossy(), None);
                true
            }
            ProjectPickerItem::BrowseDir { path, is_git, .. } => {
                if is_git {
                    self.add_project_path(&path.to_string_lossy(), None);
                    true
                } else {
                    let next_q = format!("{}/", shorten_home_path(&path));
                    if let Some(ModalState::ProjectPicker { query, cursor }) = &mut self.modal {
                        *query = next_q;
                        *cursor = 0;
                    }
                    false
                }
            }
            ProjectPickerItem::OpenFinderDialog => {
                self.spawn_folder_picker_dialog();
                true
            }
            ProjectPickerItem::AddCustomPath { path } => {
                self.add_project_path(&path, None);
                true
            }
        }
    }

    pub fn add_project_path(&mut self, raw_path: &str, custom_name: Option<String>) {
        let expanded = if let Some(rest) = raw_path.strip_prefix("~/") {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(rest)
        } else {
            PathBuf::from(raw_path.trim())
        };
        if !expanded.exists() {
            self.set_toast(format!("Path does not exist: {}", expanded.display()), true);
            return;
        }
        let (root, _) = match discover_repo_roots(&expanded) {
            Ok(r) => r,
            Err(e) => {
                self.set_toast(format!("{e:#}"), true);
                return;
            }
        };
        let wts = list_worktrees_fast(&root).unwrap_or_default();
        let pi = self.manifest.ensure_project(&root, custom_name);
        self.manifest.reconcile_worktrees(pi, &wts, None);
        self.manifest.projects[pi].collapsed = false;
        self.show_sidebar = true;
        let pname = self.manifest.projects[pi].name.clone();
        self.switch_to_env(pi, 0, true);
        self.set_toast(format!("Added project `{pname}`"), false);
    }

    pub fn create_environment(
        &mut self,
        project_idx: usize,
        name: &str,
        branch_opt: Option<&str>,
        is_worktree: bool,
        open_term: bool,
    ) {
        let Some(proj) = self.manifest.projects.get(project_idx).cloned() else {
            return;
        };
        let display_name = name.trim();
        if display_name.is_empty() {
            self.set_toast("Environment name cannot be empty", true);
            return;
        }
        let branch = branch_opt
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| slugify_env_to_branch(display_name));

        let (kind, env_path, note) = if is_worktree {
            match create_worktree(&proj.root_path, &self.config, &branch, None) {
                Ok((p, notes)) => (EnvKind::Worktree, p, notes.join(", ")),
                Err(e) => {
                    self.set_toast(format!("{e:#}"), true);
                    return;
                }
            }
        } else {
            let from_name = self
                .active_env()
                .map(|e| e.name.clone())
                .unwrap_or_else(|| "prev".to_string());
            match switch_branch_with_stash(&proj.root_path, &branch, &from_name, true, None) {
                Ok((saved_stash, _)) => {
                    if let Some((ppi, pei)) = self.active_env_indices()
                        && ppi == project_idx
                        && let Some(pe) = self.manifest.projects[ppi].environments.get_mut(pei)
                    {
                        pe.stash_label = saved_stash;
                    }
                    (EnvKind::Branch, proj.root_path.clone(), String::new())
                }
                Err(e) => {
                    self.set_toast(format!("{e:#}"), true);
                    return;
                }
            }
        };

        let id = self.manifest.alloc_id("env");
        let entry = EnvironmentEntry::new(
            id.clone(),
            display_name.to_string(),
            kind,
            branch.clone(),
            env_path.clone(),
        );
        self.manifest.projects[project_idx].collapsed = false;
        self.manifest.projects[project_idx].environments.push(entry);
        let new_ei = self.manifest.projects[project_idx].environments.len() - 1;

        if is_worktree {
            if let Ok(fast) = list_worktrees_fast(&proj.root_path) {
                self.worktrees = fast;
            }
            self.spawn_worktrees_refresh();
        }
        self.show_sidebar = true;
        self.switch_to_env(project_idx, new_ei, true);

        if let Some(st) = self.sessions.get_state_mut(&id) {
            let suffix = if note.is_empty() {
                String::new()
            } else {
                format!(" ({note})")
            };
            st.push_system(
                format!(
                    "Created [{}] environment `{display_name}` on branch `{branch}`{suffix}",
                    kind.short_badge()
                ),
                false,
            );
        }
        if open_term {
            let _ = self.ptys.ensure_for_env(&id, &env_path, 24, 80);
            self.set_center_tab(CenterTab::Term);
        } else {
            self.set_center_tab(CenterTab::Chat);
        }
        self.save_workspace_state();
        self.set_toast(
            format!("Environment `{display_name}` ({branch}) ready"),
            false,
        );
    }

    pub fn remove_environment(&mut self, project_idx: usize, env_idx: usize, force: bool) {
        let Some(proj) = self.manifest.projects.get(project_idx).cloned() else {
            return;
        };
        if proj.environments.len() <= 1 {
            self.set_toast("Cannot remove the last environment of a project", true);
            return;
        }
        let Some(env) = proj.environments.get(env_idx).cloned() else {
            return;
        };

        self.sessions.stop_all_for_env(&env.id);
        self.ptys.remove_env(&env.id);

        if env.kind == EnvKind::Worktree {
            if let Err(err) = remove_worktree(&proj.root_path, &env.path, force) {
                self.set_toast(format!("{err:#}"), true);
                return;
            }
        }

        self.sessions.remove_env_sessions(&env.id);
        self.manifest.projects[project_idx]
            .environments
            .remove(env_idx);
        let next_ei = env_idx.min(self.manifest.projects[project_idx].environments.len() - 1);
        self.switch_to_env(project_idx, next_ei, false);
        self.save_workspace_state();
        self.set_toast(format!("Removed environment `{}`", env.name), false);
    }

    pub fn remove_project(&mut self, project_idx: usize) -> bool {
        if self.manifest.projects.len() <= 1 {
            self.set_toast("Cannot remove the only project", true);
            return false;
        }
        if project_idx >= self.manifest.projects.len() {
            return false;
        }
        let was_active = self.active_project_idx() == Some(project_idx);
        let removed = self.manifest.projects.remove(project_idx);
        for e in &removed.environments {
            self.sessions.stop_all_for_env(&e.id);
            self.sessions.remove_env_sessions(&e.id);
            self.ptys.remove_env(&e.id);
        }
        if was_active {
            let next_pi = project_idx.min(self.manifest.projects.len() - 1);
            self.switch_to_env(next_pi, 0, true);
        }
        let row_len = self.sidebar_rows().len();
        if row_len == 0 {
            self.sidebar_cursor = 0;
        } else {
            self.sidebar_cursor = self.sidebar_cursor.min(row_len - 1);
        }
        self.save_workspace_state();
        self.set_toast(
            format!("Removed project `{}` from list (files on disk kept)", removed.name),
            false,
        );
        true
    }

    pub fn prompt_remove_project(&mut self, project_idx: usize, return_to_picker: bool) {
        if self.manifest.projects.len() <= 1 {
            self.set_toast("Cannot remove the only project", true);
            return;
        }
        let Some(proj) = self.manifest.projects.get(project_idx) else {
            return;
        };
        self.modal = Some(ModalState::ConfirmRemoveProject {
            project_idx,
            project_name: proj.name.clone(),
            root_path: proj.root_path.clone(),
            env_count: proj.environments.len(),
            return_to_picker,
        });
    }

    pub fn handle_right_click(&mut self, col: u16, row: u16) -> bool {
        // 1. Inside ProjectPicker modal: right-click a saved project to open/remove from list
        if let Some(ModalState::ProjectPicker { query, .. }) = self.modal.clone() {
            if let Some(list_area) = self.hit_map.modal_list
                && rect_contains(Some(list_area), col, row)
            {
                let items = self.filtered_project_picker_items(&query);
                let rel_y = row.saturating_sub(list_area.y) as usize;
                let slot = rel_y / 2;
                if let Some(ProjectPickerItem::Saved {
                    project_idx, name, ..
                }) = items.get(slot)
                {
                    let pi = *project_idx;
                    let mut menu_items = vec![ContextMenuItem {
                        label: "Open project".to_string(),
                        danger: false,
                        action: ContextMenuAction::OpenProject(pi),
                    }];
                    if self.manifest.projects.len() > 1 {
                        menu_items.push(ContextMenuItem {
                            label: "Remove from list (keep files)".to_string(),
                            danger: true,
                            action: ContextMenuAction::RemoveProject {
                                project_idx: pi,
                                return_to_picker: true,
                            },
                        });
                    }
                    self.context_menu = Some(ContextMenuState {
                        x: col,
                        y: row,
                        title: name.clone(),
                        items: menu_items,
                        cursor: 0,
                    });
                    return true;
                }
            }
            return false;
        }

        if self.modal.is_some() {
            return false;
        }

        // 2. Sidebar rows: ProjectHeader & EnvItem
        for (rect, srow) in self.hit_map.sidebar_rows.clone() {
            if rect_contains(Some(rect), col, row) {
                match srow {
                    SidebarRow::ProjectHeader { project_idx } => {
                        let Some(proj) = self.manifest.projects.get(project_idx) else {
                            return false;
                        };
                        let mut menu_items = vec![
                            ContextMenuItem {
                                label: "New environment".to_string(),
                                danger: false,
                                action: ContextMenuAction::NewEnvForProject(project_idx),
                            },
                            ContextMenuItem {
                                label: "Rename project".to_string(),
                                danger: false,
                                action: ContextMenuAction::RenameProject(project_idx),
                            },
                        ];
                        if self.manifest.projects.len() > 1 {
                            menu_items.push(ContextMenuItem {
                                label: "Remove from list (keep files)".to_string(),
                                danger: true,
                                action: ContextMenuAction::RemoveProject {
                                    project_idx,
                                    return_to_picker: false,
                                },
                            });
                        }
                        self.context_menu = Some(ContextMenuState {
                            x: col,
                            y: row,
                            title: proj.name.clone(),
                            items: menu_items,
                            cursor: 0,
                        });
                        return true;
                    }
                    SidebarRow::EnvItem {
                        project_idx,
                        env_idx,
                    } => {
                        let Some(proj) = self.manifest.projects.get(project_idx) else {
                            return false;
                        };
                        let Some(env) = proj.environments.get(env_idx) else {
                            return false;
                        };
                        let mut menu_items = vec![
                            ContextMenuItem {
                                label: "Switch to environment".to_string(),
                                danger: false,
                                action: ContextMenuAction::SwitchEnv(project_idx, env_idx),
                            },
                            ContextMenuItem {
                                label: "New chat tab".to_string(),
                                danger: false,
                                action: ContextMenuAction::NewChatTabForEnv {
                                    env_id: env.id.clone(),
                                },
                            },
                            ContextMenuItem {
                                label: "Open terminal".to_string(),
                                danger: false,
                                action: ContextMenuAction::OpenTermForEnv {
                                    project_idx,
                                    env_idx,
                                },
                            },
                            ContextMenuItem {
                                label: "Rename environment".to_string(),
                                danger: false,
                                action: ContextMenuAction::RenameEnv(project_idx, env_idx),
                            },
                        ];
                        if proj.environments.len() > 1 {
                            menu_items.push(ContextMenuItem {
                                label: "Remove environment".to_string(),
                                danger: true,
                                action: ContextMenuAction::RemoveEnv(project_idx, env_idx),
                            });
                        }
                        self.context_menu = Some(ContextMenuState {
                            x: col,
                            y: row,
                            title: env.name.clone(),
                            items: menu_items,
                            cursor: 0,
                        });
                        return true;
                    }
                }
            }
        }

        // 3. Chat tabs
        if let Some(eid) = self.active_env_id.clone() {
            for (rect, chat_id) in self.hit_map.chat_tabs.clone() {
                if rect_contains(Some(rect), col, row) {
                    let title = self
                        .sessions
                        .tabs_for_env(&eid)
                        .iter()
                        .find(|t| t.id == chat_id)
                        .map(|t| t.title.clone())
                        .unwrap_or_else(|| "Chat".to_string());
                    let tab_count = self.sessions.tabs_for_env(&eid).len();
                    let mut menu_items = vec![
                        ContextMenuItem {
                            label: "Rename tab".to_string(),
                            danger: false,
                            action: ContextMenuAction::RenameChatTab {
                                env_id: eid.clone(),
                                chat_id,
                            },
                        },
                        ContextMenuItem {
                            label: "New chat tab".to_string(),
                            danger: false,
                            action: ContextMenuAction::NewChatTab {
                                env_id: eid.clone(),
                            },
                        },
                    ];
                    if tab_count > 1 {
                        menu_items.push(ContextMenuItem {
                            label: "Close tab".to_string(),
                            danger: true,
                            action: ContextMenuAction::CloseChatTab {
                                env_id: eid,
                                chat_id,
                            },
                        });
                    }
                    self.context_menu = Some(ContextMenuState {
                        x: col,
                        y: row,
                        title,
                        items: menu_items,
                        cursor: 0,
                    });
                    return true;
                }
            }

            // 4. Term tabs
            for (rect, term_id) in self.hit_map.term_tabs.clone() {
                if rect_contains(Some(rect), col, row) {
                    let title = self
                        .ptys
                        .tabs_for_env(&eid)
                        .iter()
                        .find(|t| t.id == term_id)
                        .map(|t| t.title.clone())
                        .unwrap_or_else(|| "Term".to_string());
                    let tab_count = self.ptys.tabs_for_env(&eid).len();
                    let mut menu_items = vec![
                        ContextMenuItem {
                            label: "Rename tab".to_string(),
                            danger: false,
                            action: ContextMenuAction::RenameTermTab {
                                env_id: eid.clone(),
                                term_id,
                            },
                        },
                        ContextMenuItem {
                            label: "New term tab".to_string(),
                            danger: false,
                            action: ContextMenuAction::NewTermTab {
                                env_id: eid.clone(),
                            },
                        },
                    ];
                    if tab_count > 1 {
                        menu_items.push(ContextMenuItem {
                            label: "Close tab".to_string(),
                            danger: true,
                            action: ContextMenuAction::CloseTermTab {
                                env_id: eid,
                                term_id,
                            },
                        });
                    }
                    self.context_menu = Some(ContextMenuState {
                        x: col,
                        y: row,
                        title,
                        items: menu_items,
                        cursor: 0,
                    });
                    return true;
                }
            }
        }

        false
    }

    fn handle_context_menu_key(&mut self, key: KeyEvent) {
        let Some(menu) = &mut self.context_menu else {
            return;
        };
        match key.code {
            KeyCode::Esc => {
                self.context_menu = None;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                menu.cursor = menu.cursor.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if menu.cursor + 1 < menu.items.len() {
                    menu.cursor += 1;
                }
            }
            KeyCode::Enter => {
                let action = menu.items.get(menu.cursor).map(|i| i.action.clone());
                self.context_menu = None;
                if let Some(act) = action {
                    self.execute_context_menu_action(act);
                }
            }
            _ => {}
        }
    }

    fn execute_context_menu_action(&mut self, action: ContextMenuAction) {
        match action {
            ContextMenuAction::OpenProject(pi) => {
                if pi < self.manifest.projects.len() {
                    self.switch_to_env(pi, 0, true);
                    self.modal = None;
                }
            }
            ContextMenuAction::NewEnvForProject(pi) => {
                if let Some(proj) = self.manifest.projects.get(pi) {
                    self.modal = Some(ModalState::NewEnvironment {
                        project_idx: pi,
                        project_name: proj.name.clone(),
                        name: String::new(),
                        branch: String::new(),
                        is_worktree: true,
                        open_term: false,
                        field: 0,
                    });
                }
            }
            ContextMenuAction::RenameProject(pi) => {
                if let Some(proj) = self.manifest.projects.get(pi) {
                    self.modal = Some(ModalState::RenameItem {
                        target: RenameTarget::Project(pi),
                        label: "Project".into(),
                        value: proj.name.clone(),
                    });
                }
            }
            ContextMenuAction::RemoveProject {
                project_idx,
                return_to_picker,
            } => {
                self.prompt_remove_project(project_idx, return_to_picker);
            }
            ContextMenuAction::SwitchEnv(pi, ei) => {
                self.switch_to_env(pi, ei, true);
            }
            ContextMenuAction::NewChatTabForEnv { env_id } => {
                if let Some((pi, ei)) = self.manifest.find_env_by_id(&env_id) {
                    self.switch_to_env(pi, ei, true);
                }
                if let Some(cwd) = self.active_env_path() {
                    self.sessions
                        .create_chat_tab(&env_id, &cwd, self.config.engine, None);
                    self.sessions
                        .start_or_ensure_actor(&env_id, &cwd, &self.config, None, None, None);
                    self.set_center_tab(CenterTab::Chat);
                    self.save_workspace_state();
                }
            }
            ContextMenuAction::OpenTermForEnv {
                project_idx,
                env_idx,
            } => {
                self.switch_to_env(project_idx, env_idx, true);
                self.set_center_tab(CenterTab::Term);
            }
            ContextMenuAction::RenameEnv(pi, ei) => {
                if let Some(env) = self
                    .manifest
                    .projects
                    .get(pi)
                    .and_then(|p| p.environments.get(ei))
                {
                    self.modal = Some(ModalState::RenameItem {
                        target: RenameTarget::Environment(pi, ei),
                        label: "Environment".into(),
                        value: env.name.clone(),
                    });
                }
            }
            ContextMenuAction::RemoveEnv(pi, ei) => {
                if let Some(env) = self
                    .manifest
                    .projects
                    .get(pi)
                    .and_then(|p| p.environments.get(ei))
                    .cloned()
                {
                    let dirty = env.kind == EnvKind::Worktree
                        && read_status_v2(&env.path).0.is_dirty();
                    if dirty {
                        self.modal = Some(ModalState::ConfirmDeleteWorktree {
                            path: env.path,
                            branch_label: env.name,
                            is_dirty: true,
                        });
                    } else {
                        self.remove_environment(pi, ei, false);
                    }
                }
            }
            ContextMenuAction::RenameChatTab { env_id, chat_id } => {
                let cur = self
                    .sessions
                    .tabs_for_env(&env_id)
                    .iter()
                    .find(|t| t.id == chat_id)
                    .map(|t| t.title.clone())
                    .unwrap_or_default();
                self.modal = Some(ModalState::RenameItem {
                    target: RenameTarget::ChatTab { env_id, chat_id },
                    label: "Chat Tab".into(),
                    value: cur,
                });
            }
            ContextMenuAction::CloseChatTab { env_id, chat_id } => {
                self.sessions.close_chat_tab(&env_id, chat_id);
                self.save_workspace_state();
            }
            ContextMenuAction::NewChatTab { env_id } => {
                if let Some(cwd) = self.active_env_path() {
                    self.sessions
                        .create_chat_tab(&env_id, &cwd, self.config.engine, None);
                    self.sessions
                        .start_or_ensure_actor(&env_id, &cwd, &self.config, None, None, None);
                    self.save_workspace_state();
                }
            }
            ContextMenuAction::RenameTermTab { env_id, term_id } => {
                let cur = self
                    .ptys
                    .tabs_for_env(&env_id)
                    .iter()
                    .find(|t| t.id == term_id)
                    .map(|t| t.title.clone())
                    .unwrap_or_default();
                self.modal = Some(ModalState::RenameItem {
                    target: RenameTarget::TermTab { env_id, term_id },
                    label: "Terminal Tab".into(),
                    value: cur,
                });
            }
            ContextMenuAction::CloseTermTab { env_id, term_id } => {
                self.ptys.close_tab(&env_id, term_id);
                self.save_workspace_state();
            }
            ContextMenuAction::NewTermTab { env_id } => {
                if let Some(cwd) = self.active_env_path() {
                    let _ = self.ptys.create_tab(&env_id, &cwd, 24, 80, None);
                    self.save_workspace_state();
                }
            }
        }
    }

    pub fn active_worktree(&self) -> Option<&WorktreeInfo> {
        self.worktrees.get(self.active_worktree_idx)
    }

    pub fn set_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some((msg.into(), is_error, Instant::now()));
    }

    pub fn active_toast(&self) -> Option<(&str, bool)> {
        if let Some((msg, is_err, ts)) = &self.toast
            && ts.elapsed() < Duration::from_secs(5)
        {
            return Some((msg.as_str(), *is_err));
        }
        None
    }

    /// Runs `git worktree list` + `git status` asynchronously on a blocking pool thread.
    pub fn spawn_worktrees_refresh(&self) {
        if self
            .wt_refresh_inflight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let root = self.main_repo_root.clone();
        let tx = self.bg_tx.clone();
        let flag = Arc::clone(&self.wt_refresh_inflight);
        tokio::task::spawn_blocking(move || {
            let res = list_worktrees(&root);
            flag.store(false, Ordering::SeqCst);
            if let Ok(list) = res {
                let _ = tx.send(BgEvent::WorktreesUpdated(list));
            }
        });
    }

    /// Scans `.kiro/` and `~/.kiro/` asynchronously off the UI thread.
    pub fn spawn_catalog_refresh(&self, worktree_path: &Path) {
        let wt = worktree_path.to_path_buf();
        let tx = self.bg_tx.clone();
        tokio::task::spawn_blocking(move || {
            let cat = KiroCatalog::scan(&wt);
            let _ = tx.send(BgEvent::CatalogUpdated(wt, cat));
        });
    }

    pub fn spawn_workspace_files_refresh(&self, worktree_path: &Path) {
        let wt = worktree_path.to_path_buf();
        let tx = self.bg_tx.clone();
        tokio::task::spawn_blocking(move || {
            let files = list_tracked_files(&wt);
            let _ = tx.send(BgEvent::WorkspaceFilesUpdated(wt, files));
        });
    }

    pub fn spawn_cli_discovery(&mut self, force: bool) {
        if self
            .cli_refresh_inflight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let kiro_bin = self.config.kiro_bin.clone();
        let tx = self.bg_tx.clone();
        let inflight = self.cli_refresh_inflight.clone();
        tokio::spawn(async move {
            if let Some(caps) = discover_cli_capabilities(&kiro_bin, force).await {
                let _ = tx.send(BgEvent::CliCapabilitiesUpdated(caps));
            }
            inflight.store(false, Ordering::SeqCst);
        });
    }

    pub fn spawn_kiro_cli_subcommand(
        &mut self,
        title: impl Into<String>,
        args: Vec<String>,
        refresh_catalog: bool,
    ) {
        self.spawn_kiro_cli_subcommand_inner(title, args, refresh_catalog, false);
    }

    fn spawn_kiro_cli_subcommand_inner(
        &mut self,
        title: impl Into<String>,
        args: Vec<String>,
        refresh_catalog: bool,
        refresh_cli: bool,
    ) {
        let kiro_bin = self.config.kiro_bin.clone();
        let cwd = self
            .active_env_path()
            .unwrap_or_else(|| self.main_repo_root.clone());
        let title = title.into();
        let tx = self.bg_tx.clone();
        self.set_toast(format!("Running `kiro-cli {}`…", args.join(" ")), false);
        tokio::spawn(async move {
            let out = tokio::process::Command::new(&kiro_bin)
                .args(&args)
                .current_dir(&cwd)
                .output()
                .await;
            let text = match out {
                Ok(o) => {
                    let stdout = strip_ansi_codes(&String::from_utf8_lossy(&o.stdout));
                    let stderr = strip_ansi_codes(&String::from_utf8_lossy(&o.stderr));
                    if stdout.trim().is_empty() && stderr.trim().is_empty() {
                        format!("(exited with {})", o.status)
                    } else if stderr.trim().is_empty() {
                        stdout
                    } else if stdout.trim().is_empty() {
                        stderr
                    } else {
                        format!("{stdout}\n--- stderr ---\n{stderr}")
                    }
                }
                Err(err) => format!("Failed to execute `{kiro_bin}`: {err}"),
            };
            let _ = tx.send(BgEvent::CliCommandOutput {
                title,
                output: text,
                refresh_catalog,
                refresh_cli,
            });
        });
    }

    fn run_interactive_cli_in_term(&mut self, args: &[String]) {
        let Some((eid, cwd)) = self.active_env_ctx() else {
            return;
        };
        let mut line = self.config.kiro_bin.clone();
        for a in args {
            line.push(' ');
            if a.contains(char::is_whitespace) || a.contains('\'') {
                line.push('\'');
                line.push_str(&a.replace('\'', "'\\''"));
                line.push('\'');
            } else {
                line.push_str(a);
            }
        }
        if let Ok(pty) = self.ptys.ensure_for_env(&eid, &cwd, 24, 80) {
            pty.send_bytes(format!("{line}\r").as_bytes());
        }
        self.set_center_tab(CenterTab::Term);
        self.set_toast(format!("Opened interactive `{line}` in Term"), false);
    }

    pub fn spawn_git_view_refresh(&mut self) {
        let Some(wt) = self.active_worktree().cloned() else {
            return;
        };
        let all_wts = self.worktrees.clone();
        let tx = self.bg_tx.clone();
        tokio::task::spawn_blocking(move || {
            let snap = load_git_view_snapshot(&wt.path, &all_wts);
            let _ = tx.send(BgEvent::GitSnapshotUpdated {
                worktree: wt.path,
                snapshot: snap,
            });
        });
    }

    pub fn handle_bg_event(&mut self, ev: BgEvent) {
        match ev {
            BgEvent::WorktreesUpdated(list) => {
                if list.is_empty() {
                    return;
                }
                let prev_path = self.active_env_path();
                self.worktrees = list;
                if let Some(pi) = self.active_project_idx()
                    && self.manifest.reconcile_worktrees(
                        pi,
                        &self.worktrees,
                        self.active_env_id.as_deref(),
                    )
                {
                    self.save_workspace_state();
                }
                if let Some(p) = prev_path
                    && let Some(idx) = self.worktrees.iter().position(|w| w.path == p)
                {
                    self.active_worktree_idx = idx;
                } else {
                    self.active_worktree_idx =
                        self.active_worktree_idx.min(self.worktrees.len() - 1);
                }
            }
            BgEvent::CatalogUpdated(wt, cat) => {
                if self
                    .active_worktree()
                    .map(|w| w.path == wt)
                    .unwrap_or(false)
                {
                    self.catalog = cat;
                }
            }
            BgEvent::WorkspaceFilesUpdated(wt, files) => {
                if self
                    .active_worktree()
                    .map(|w| w.path == wt)
                    .unwrap_or(false)
                {
                    self.workspace_files = files;
                }
            }
            BgEvent::CliCommandOutput {
                title,
                output,
                refresh_catalog,
                refresh_cli,
            } => {
                if refresh_catalog
                    && let Some(cwd) = self.active_env_path()
                {
                    self.spawn_catalog_refresh(&cwd);
                }
                if refresh_cli {
                    self.spawn_cli_discovery(true);
                }
                self.modal = Some(ModalState::FileViewer {
                    title,
                    content: output,
                    scroll: 0,
                });
            }
            BgEvent::CliCapabilitiesUpdated(caps) => {
                let diff = caps.diff_since(&self.cli_caps);
                let new_ver = caps.version.clone();
                let cmd_count = caps.commands.len();
                self.cli_caps = caps;
                if let Some(d) = diff {
                    let mut all_new = d.added_commands.clone();
                    all_new.extend(d.added_subcommands.iter().cloned());
                    let summary = if all_new.is_empty() {
                        format!(
                            "kiro-cli updated {} → {} — Ctrl+R to reload session",
                            d.prev_version, d.new_version
                        )
                    } else {
                        let preview = all_new
                            .iter()
                            .take(4)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ");
                        let more = if all_new.len() > 4 {
                            format!(" +{} more", all_new.len() - 4)
                        } else {
                            String::new()
                        };
                        format!(
                            "kiro-cli {} → {} (+{} new: {preview}{more})",
                            d.prev_version,
                            d.new_version,
                            all_new.len()
                        )
                    };
                    self.set_toast(summary.clone(), false);
                    if let Some(eid) = self.active_env_id.clone()
                        && let Some(st) = self.sessions.get_state_mut(&eid)
                    {
                        st.push_system(summary, false);
                    }
                } else if !new_ver.is_empty()
                    && self
                        .active_toast()
                        .map(|(m, _)| m.starts_with("Scanning installed kiro-cli"))
                        .unwrap_or(false)
                {
                    self.set_toast(
                        format!("kiro-cli {new_ver} synced ({cmd_count} commands)"),
                        false,
                    );
                }
            }
            BgEvent::LocalReposDiscovered(repos) => {
                self.repos_scan_inflight = false;
                self.discovered_repos = repos;
            }
            BgEvent::FolderPicked(path) => {
                self.add_project_path(&path.to_string_lossy(), None);
            }
            BgEvent::GitSnapshotUpdated { worktree, snapshot } => {
                if self
                    .active_worktree()
                    .map(|w| w.path == worktree)
                    .unwrap_or(false)
                {
                    let len = match self.git_view.sub_tab {
                        GitSubTab::Changes => snapshot.changed_files.len(),
                        GitSubTab::Branches => snapshot.branches.len(),
                        GitSubTab::Commits => snapshot.commits.len(),
                    };
                    self.git_view.snapshot = snapshot;
                    self.git_view.cursor = if len == 0 {
                        0
                    } else {
                        self.git_view.cursor.min(len - 1)
                    };
                    self.request_selected_git_diff_async();
                }
            }
            BgEvent::GitDiffUpdated {
                req_seq,
                title,
                diff,
            } => {
                if req_seq == self.git_view.req_seq {
                    self.git_view.diff_title = title;
                    self.git_view.current_diff = diff;
                    self.git_view.diff_scroll = 0;
                }
            }
        }
    }

    pub fn on_fs_changed(&mut self) {
        if let Some(wt) = self.active_worktree().cloned() {
            self.spawn_catalog_refresh(&wt.path);
        }
        if self.center_tab == CenterTab::Git {
            self.spawn_git_view_refresh();
        }
    }

    pub fn switch_to_worktree_idx(&mut self, idx: usize, auto_start_session: bool) {
        if idx >= self.worktrees.len() {
            return;
        }
        let target_path = self.worktrees[idx].path.clone();
        if let Some(pi) = self.active_project_idx()
            && let Some(ei) = self.manifest.find_env_by_path(pi, &target_path)
        {
            self.switch_to_env(pi, ei, auto_start_session);
            return;
        }
        self.active_worktree_idx = idx;
    }

    pub fn handle_routed_session_event(&mut self, routed: RoutedSessionEvent) {
        let env_id_for_chat = self.sessions.env_id_for_chat(routed.chat_id).map(str::to_string);
        let is_focused = env_id_for_chat
            .as_deref()
            .zip(self.active_env_id.as_deref())
            .map(|(a, b)| a == b)
            .unwrap_or(false)
            && self
                .active_env_id
                .as_deref()
                .and_then(|eid| self.sessions.active_tab_id(eid))
                == Some(routed.chat_id);
        let is_perm = matches!(routed.event, SessionEvent::PermissionRequested { .. });
        let is_turn_done = matches!(routed.event, SessionEvent::TurnFinished { .. });
        let created_sid = match &routed.event {
            SessionEvent::SessionCreated { session_id, .. } => Some(session_id.clone()),
            _ => None,
        };

        if is_perm && is_focused {
            self.perm_cursor = 0;
        }

        let Some(st) = self.sessions.get_state_by_id_mut(routed.chat_id) else {
            return;
        };
        let finished_credits = st.apply_event(routed.event, is_focused);

        if let Some(sid) = created_sid {
            self.sessions
                .update_saved_tab_session_id(routed.chat_id, sid);
            self.save_workspace_state();
        }

        if let Some(turn_cr) = finished_credits {
            let branch = env_id_for_chat
                .as_deref()
                .and_then(|eid| self.manifest.find_env_by_id(eid))
                .and_then(|(pi, ei)| self.manifest.projects[pi].environments.get(ei))
                .map(|e| e.branch.clone())
                .unwrap_or_else(|| "branch".to_string());
            let st_ref = self.sessions.get_state_by_id(routed.chat_id);
            let rec = UsageRecord {
                ts: Utc::now(),
                repo: self.main_repo_root.to_string_lossy().to_string(),
                worktree: routed.worktree.to_string_lossy().to_string(),
                branch: branch.clone(),
                session_id: st_ref
                    .and_then(|s| s.acp_session_id.clone())
                    .unwrap_or_default(),
                agent: st_ref
                    .map(|s| s.current_agent.clone())
                    .unwrap_or_else(|| "default".to_string()),
                model: st_ref
                    .map(|s| s.current_model.clone())
                    .unwrap_or_else(|| "auto".to_string()),
                credits: turn_cr,
                context_pct: st_ref.map(|s| s.context_pct),
            };
            self.telemetry.record_turn(rec);
            self.spawn_worktrees_refresh();
            if is_focused && self.center_tab == CenterTab::Git {
                self.spawn_git_view_refresh();
            }
            if !is_focused && self.config.bell_on_attention {
                emit_attention_bell(&format!("Turn finished in {branch}"));
            }
        } else if is_perm && !is_focused && self.config.bell_on_attention {
            let branch = self
                .worktrees
                .iter()
                .find(|w| w.path == routed.worktree)
                .map(WorktreeInfo::display_name)
                .unwrap_or_else(|| "worktree".to_string());
            emit_attention_bell(&format!("Permission needed in {branch}"));
        } else if is_turn_done {
            self.spawn_worktrees_refresh();
        }
    }

    pub fn current_slash_suggestions(&self) -> Vec<SlashEntry> {
        let text = self.input.text();
        if self.input.lines().len() != 1 || !text.starts_with('/') {
            return Vec::new();
        }
        let lower = text.to_lowercase();

        if let Some(prefix_cmd) = ["/wt switch ", "/worktree switch ", "/wt rm ", "/worktree rm "]
            .iter()
            .find(|p| lower.starts_with(*p))
        {
            let query = lower[prefix_cmd.len()..].trim();
            return self
                .worktrees
                .iter()
                .filter(|w| {
                    let b = w.display_name().to_lowercase();
                    query.is_empty() || b.contains(query)
                })
                .map(|w| SlashEntry {
                    cmd: format!("{}{}", prefix_cmd, w.display_name()),
                    execute_on_enter: true,
                    desc: format!("{}", w.path.display()),
                    badge: "",
                })
                .collect();
        }

        if let Some(space_idx) = text.find(' ') {
            let head = &lower[..space_idx];
            let rest = &lower[space_idx + 1..];
            if head == "/cli" || head == "/kiro" {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                let trailing_space = rest.ends_with(' ');
                if parts.is_empty() || (parts.len() == 1 && !trailing_space) {
                    let q = parts.first().copied().unwrap_or("");
                    return self
                        .cli_caps
                        .commands
                        .iter()
                        .filter(|c| c.name != "help" && (q.is_empty() || c.name.contains(q)))
                        .map(|c| SlashEntry {
                            cmd: if c.subcommands.is_empty() {
                                format!("{head} {}", c.name)
                            } else {
                                format!("{head} {} ", c.name)
                            },
                            execute_on_enter: c.subcommands.is_empty(),
                            desc: c.description.clone(),
                            badge: "cli",
                        })
                        .collect();
                } else if parts.len() == 1 || (parts.len() == 2 && !trailing_space) {
                    let cmd_name = parts[0];
                    let q = parts.get(1).copied().unwrap_or("");
                    if let Some(cmd) = self.cli_caps.find_command(cmd_name) {
                        return cmd
                            .subcommands
                            .iter()
                            .filter(|s| q.is_empty() || s.name.contains(q))
                            .map(|s| SlashEntry {
                                cmd: format!("{head} {cmd_name} {}", s.name),
                                execute_on_enter: true,
                                desc: s.description.clone(),
                                badge: "cli",
                            })
                            .collect();
                    }
                }
                return Vec::new();
            }
            if !rest.contains(' ') {
                let cmd_name = match head.trim_start_matches('/') {
                    "agents" | "mode" => "agent",
                    "setting" => "settings",
                    "power" => "powers",
                    "doctor" => "diagnostic",
                    other => other,
                };
                if let Some(cmd) = self.cli_caps.find_command(cmd_name) {
                    let q = rest.trim();
                    return cmd
                        .subcommands
                        .iter()
                        .filter(|s| q.is_empty() || s.name.contains(q))
                        .map(|s| SlashEntry {
                            cmd: format!("{head} {}", s.name),
                            execute_on_enter: true,
                            desc: s.description.clone(),
                            badge: "cli",
                        })
                        .collect();
                }
            }
            return Vec::new();
        }

        let query_body = lower.trim_start_matches('/');
        let mut out: Vec<SlashEntry> = BUILTIN_SLASH_SUGGESTIONS
            .iter()
            .filter(|s| s.cmd.trim().starts_with(&lower))
            .map(|s| SlashEntry {
                cmd: s.cmd.to_string(),
                execute_on_enter: s.execute_on_enter,
                desc: s.desc.to_string(),
                badge: "",
            })
            .collect();

        if let Some(eid) = self.active_env_id.as_deref()
            && let Some(st) = self.sessions.get_state(eid)
        {
            for rc in &st.remote_commands {
                let rc_lower = rc.name.to_lowercase();
                let matches = rc_lower.starts_with(&lower)
                    || (!query_body.is_empty() && rc_lower.contains(query_body));
                if matches && !out.iter().any(|e| e.cmd.trim().eq_ignore_ascii_case(&rc.name)) {
                    let (cmd, execute_on_enter, desc) = if let Some(hint) = &rc.input_hint {
                        (
                            format!("{} ", rc.name),
                            false,
                            if rc.description.is_empty() {
                                hint.clone()
                            } else {
                                format!("{} ({hint})", rc.description)
                            },
                        )
                    } else {
                        (rc.name.clone(), true, rc.description.clone())
                    };
                    out.push(SlashEntry {
                        cmd,
                        execute_on_enter,
                        desc,
                        badge: "acp",
                    });
                }
            }
        }

        for dc in &self.cli_caps.commands {
            if CliCapabilities::is_hidden_top_level(&dc.name) {
                continue;
            }
            let slash = format!("/{}", dc.name);
            let matches = slash.starts_with(&lower)
                || (!query_body.is_empty() && dc.name.to_lowercase().contains(query_body));
            if matches && !out.iter().any(|e| e.cmd.trim().eq_ignore_ascii_case(&slash)) {
                let has_subs = !dc.subcommands.is_empty();
                out.push(SlashEntry {
                    cmd: if has_subs {
                        format!("{slash} ")
                    } else {
                        slash
                    },
                    execute_on_enter: !has_subs,
                    desc: dc.description.clone(),
                    badge: "cli",
                });
            }
        }
        out
    }

    pub fn handle_paste(&mut self, pasted: String) {
        if self.focus == FocusArea::TermPane && self.center_tab == CenterTab::Term {
            if let Some(eid) = self.active_env_id.clone()
                && let Some(pty) = self.ptys.get_mut(&eid)
            {
                pty.send_bytes(pasted.as_bytes());
            }
            return;
        }
        if self.focus == FocusArea::Sidebar && self.sidebar_filter_active {
            self.sidebar_filter.push_str(pasted.trim());
            self.sidebar_cursor = 0;
            return;
        }
        if let Some(ModalState::ProjectPicker { query, cursor }) = &mut self.modal {
            query.push_str(pasted.trim());
            *cursor = 0;
            return;
        }
        if self.modal.is_none() {
            self.center_tab = CenterTab::Chat;
            self.focus = FocusArea::Input;
            self.input.insert_str(&pasted);
        }
    }

    pub fn current_at_file_suggestions(&self) -> Vec<String> {
        if !self.current_slash_suggestions().is_empty() {
            return Vec::new();
        }
        let Some((_, query)) = self.active_at_token() else {
            return Vec::new();
        };
        let ql = query.to_lowercase();
        let mut matches: Vec<String> = self
            .workspace_files
            .iter()
            .filter(|f| ql.is_empty() || f.to_lowercase().contains(&ql))
            .take(12)
            .cloned()
            .collect();
        matches.sort_by_key(|f| {
            let fl = f.to_lowercase();
            let base_match = Path::new(&fl)
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with(&ql))
                .unwrap_or(false);
            (!base_match, f.len())
        });
        matches.truncate(8);
        matches
    }

    fn active_at_token(&self) -> Option<(usize, String)> {
        let line = self.input.lines().get(self.input.row)?;
        let safe_col = self.input.byte_col.min(line.len());
        let prefix = &line[..safe_col];
        let at_idx = prefix.rfind('@')?;
        if at_idx > 0 {
            let prev = prefix[..at_idx].chars().next_back()?;
            if !prev.is_whitespace() {
                return None;
            }
        }
        let query = &prefix[at_idx + 1..];
        if query.chars().any(char::is_whitespace) {
            return None;
        }
        Some((at_idx, query.to_string()))
    }

    fn complete_at_file(&mut self, chosen_path: &str) {
        let Some((at_idx, _)) = self.active_at_token() else {
            return;
        };
        let row = self.input.row;
        let safe_col = self.input.byte_col.min(self.input.lines[row].len());
        let replacement = format!("@{chosen_path} ");
        self.input.lines[row].replace_range(at_idx..safe_col, &replacement);
        self.input.byte_col = at_idx + replacement.len();
        self.slash_selected_idx = 0;
    }

    pub fn toggle_mouse_capture(&mut self) {
        self.mouse_capture_enabled = !self.mouse_capture_enabled;
        self.selection = None;
        self.drag_target = None;
        if self.mouse_capture_enabled {
            self.set_toast(
                "Mouse capture ON (click/scroll/drag-copy/nvim mouse · Alt+M off)",
                false,
            );
        } else {
            self.set_toast(
                "Mouse capture OFF (raw terminal selection/links · Alt+M back on)",
                false,
            );
        }
    }

    fn selectable_rect_at(&self, col: u16, row: u16) -> Option<Rect> {
        if let Some(modal) = &self.modal {
            if matches!(modal, ModalState::FileViewer { .. } | ModalState::Help { .. })
                && let Some(r) = self.hit_map.modal
                && r.width > 2
                && r.height > 2
            {
                let inner = Rect::new(r.x + 1, r.y + 1, r.width - 2, r.height - 2);
                if rect_contains(Some(inner), col, row) {
                    return Some(inner);
                }
            }
            return None;
        }
        if rect_contains(self.hit_map.slash_popup, col, row)
            || rect_contains(self.hit_map.permission_card, col, row)
            || rect_contains(self.hit_map.chat_jump_bottom_btn, col, row)
        {
            return None;
        }
        if let Some(r) = self.hit_map.inspector_body
            && rect_contains(Some(r), col, row)
        {
            return Some(r);
        }
        match self.center_tab {
            CenterTab::Chat => self
                .hit_map
                .chat_transcript
                .filter(|r| rect_contains(Some(*r), col, row)),
            CenterTab::Git => self
                .hit_map
                .git_diff
                .filter(|r| rect_contains(Some(*r), col, row)),
            CenterTab::Term => self
                .hit_map
                .term_inner
                .filter(|r| rect_contains(Some(*r), col, row)),
        }
    }

    fn try_forward_pty_mouse(&mut self, mouse: MouseEvent, col: u16, row: u16) -> bool {
        if self.modal.is_some()
            || self.center_tab != CenterTab::Term
            || mouse.modifiers.contains(KeyModifiers::SHIFT)
        {
            return false;
        }
        let Some(inner) = self.hit_map.term_inner else {
            return false;
        };
        let is_drag_or_up = matches!(mouse.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_));
        if !rect_contains(Some(inner), col, row)
            && !(is_drag_or_up && self.focus == FocusArea::TermPane)
        {
            return false;
        }
        let Some(eid) = self.active_env_id.clone() else {
            return false;
        };
        let Some(pty) = self.ptys.get_mut(&eid) else {
            return false;
        };
        if !pty.wants_mouse() {
            return false;
        }
        let (cc, cr) = TextSelection::clamp_point(inner, col, row);
        let rel_col = cc.saturating_sub(inner.x);
        let rel_row = cr.saturating_sub(inner.y);
        pty.send_mouse(mouse, rel_col, rel_row)
    }

    pub fn handle_mouse(&mut self, mouse: MouseEvent) -> bool {
        let col = mouse.column;
        let row = mouse.row;

        match mouse.kind {
            MouseEventKind::ScrollUp => {
                self.selection = None;
                if let Some(menu) = &mut self.context_menu {
                    menu.cursor = menu.cursor.saturating_sub(1);
                    return true;
                }
                if self.try_forward_pty_mouse(mouse, col, row) {
                    return true;
                }
                self.handle_mouse_scroll(col, row, true);
                true
            }
            MouseEventKind::ScrollDown => {
                self.selection = None;
                if let Some(menu) = &mut self.context_menu {
                    if menu.cursor + 1 < menu.items.len() {
                        menu.cursor += 1;
                    }
                    return true;
                }
                if self.try_forward_pty_mouse(mouse, col, row) {
                    return true;
                }
                self.handle_mouse_scroll(col, row, false);
                true
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.selection = None;
                if let Some(menu) = self.context_menu.clone() {
                    if let Some((_, idx)) = self
                        .hit_map
                        .context_menu_items
                        .iter()
                        .find(|(r, _)| rect_contains(Some(*r), col, row))
                    {
                        if let Some(item) = menu.items.get(*idx) {
                            let action = item.action.clone();
                            self.context_menu = None;
                            self.execute_context_menu_action(action);
                        }
                    } else {
                        self.context_menu = None;
                    }
                    return true;
                }
                // Check resize divider handles first when no modal is open (below top bar)!
                if self.modal.is_none() && row >= 2 {
                    if let Some(sc) = self.hit_map.sidebar_resize_col
                        && col.abs_diff(sc) <= 1
                    {
                        self.drag_target = Some(DragTarget::LeftSidebar);
                        return true;
                    }
                    if let Some(ic) = self.hit_map.inspector_resize_col
                        && col.abs_diff(ic) <= 1
                    {
                        self.drag_target = Some(DragTarget::RightInspector);
                        return true;
                    }
                    if self.center_tab == CenterTab::Git
                        && let Some(gc) = self.hit_map.git_split_col
                        && col.abs_diff(gc) <= 1
                    {
                        self.drag_target = Some(DragTarget::GitSplit);
                        return true;
                    }
                }
                // Inside embedded Term when foreground app (e.g. nvim) requested mouse tracking:
                if self.modal.is_none()
                    && self.center_tab == CenterTab::Term
                    && rect_contains(self.hit_map.term_inner, col, row)
                {
                    self.focus = FocusArea::TermPane;
                    if self.try_forward_pty_mouse(mouse, col, row) {
                        return true;
                    }
                }
                self.handle_mouse_left_click(col, row);
                if let Some(bounds) = self.selectable_rect_at(col, row)
                    && bounds.width > 0
                    && bounds.height > 0
                {
                    let pt = TextSelection::clamp_point(bounds, col, row);
                    self.selection = Some(TextSelection {
                        bounds,
                        anchor: pt,
                        end: pt,
                        active: true,
                    });
                }
                true
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(target) = self.drag_target {
                    match target {
                        DragTarget::LeftSidebar => {
                            if col < 12 {
                                self.show_sidebar = false;
                                self.drag_target = None;
                            } else {
                                self.show_sidebar = true;
                                self.sidebar_width = (col + 1).clamp(18, 80);
                            }
                        }
                        DragTarget::RightInspector => {
                            let from_right = self.last_term_width.saturating_sub(col);
                            if from_right < 16 {
                                self.show_inspector = false;
                                self.drag_target = None;
                            } else {
                                self.show_inspector = true;
                                self.inspector_width = from_right.clamp(26, 84);
                            }
                        }
                        DragTarget::GitSplit => {
                            if let Some(area) = self.hit_map.git_pane_area
                                && area.width > 10
                            {
                                let rel = col.saturating_sub(area.x);
                                let pct = ((rel as u32 * 100) / (area.width as u32)) as u16;
                                self.git_split_pct = pct.clamp(20, 75);
                            }
                        }
                    }
                    return true;
                }
                if let Some(sel) = &mut self.selection
                    && sel.active
                {
                    let next = TextSelection::clamp_point(sel.bounds, col, row);
                    if sel.end != next {
                        sel.end = next;
                        return true;
                    }
                    return false;
                }
                self.try_forward_pty_mouse(mouse, col, row)
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if self.drag_target.take().is_some() {
                    self.save_workspace_state();
                    return true;
                }
                if let Some(sel) = &mut self.selection
                    && sel.active
                {
                    sel.active = false;
                    if sel.is_non_empty() {
                        self.pending_copy_selection = true;
                    } else {
                        self.selection = None;
                    }
                    return true;
                }
                self.try_forward_pty_mouse(mouse, col, row)
            }
            MouseEventKind::Moved => {
                if self.try_forward_pty_mouse(mouse, col, row) {
                    return true;
                }
                let next_hover = if self.modal.is_none() && row >= 2 {
                    if let Some(sc) = self.hit_map.sidebar_resize_col
                        && col.abs_diff(sc) <= 1
                    {
                        Some(DragTarget::LeftSidebar)
                    } else if let Some(ic) = self.hit_map.inspector_resize_col
                        && col.abs_diff(ic) <= 1
                    {
                        Some(DragTarget::RightInspector)
                    } else if self.center_tab == CenterTab::Git
                        && let Some(gc) = self.hit_map.git_split_col
                        && col.abs_diff(gc) <= 1
                    {
                        Some(DragTarget::GitSplit)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if next_hover != self.hover_resize {
                    self.hover_resize = next_hover;
                    true
                } else {
                    false
                }
            }
            MouseEventKind::Down(MouseButton::Right) => {
                self.selection = None;
                if self.handle_right_click(col, row) {
                    return true;
                }
                if rect_contains(self.hit_map.term_inner, col, row)
                    && self.modal.is_none()
                    && self.center_tab == CenterTab::Term
                {
                    self.focus = FocusArea::TermPane;
                }
                self.try_forward_pty_mouse(mouse, col, row)
            }
            _ => {
                if matches!(
                    mouse.kind,
                    MouseEventKind::Down(MouseButton::Middle)
                ) && rect_contains(self.hit_map.term_inner, col, row)
                    && self.modal.is_none()
                    && self.center_tab == CenterTab::Term
                {
                    self.focus = FocusArea::TermPane;
                }
                self.try_forward_pty_mouse(mouse, col, row)
            }
        }
    }

    fn handle_mouse_scroll(&mut self, col: u16, row: u16, up: bool) {
        // 1. Active modal takes scroll priority
        if let Some(modal) = &mut self.modal {
            match modal {
                ModalState::FileViewer { scroll, .. } | ModalState::Help { scroll } => {
                    if up {
                        *scroll = scroll.saturating_sub(3);
                    } else {
                        *scroll = scroll.saturating_add(3);
                    }
                }
                ModalState::ProjectPicker { query, cursor } => {
                    let q = query.clone();
                    let cur = *cursor;
                    let len = self.filtered_project_picker_items(&q).len();
                    if let Some(ModalState::ProjectPicker { cursor, .. }) = &mut self.modal {
                        if up {
                            *cursor = cur.saturating_sub(1);
                        } else if cur + 1 < len {
                            *cursor = cur + 1;
                        }
                    }
                }
                ModalState::WorktreePalette { query: _, cursor, .. } => {
                    if up {
                        *cursor = cursor.saturating_sub(1);
                    } else {
                        *cursor = cursor.saturating_add(1);
                    }
                }
                ModalState::SearchablePicker {
                    query,
                    choices,
                    cursor,
                    ..
                } => {
                    let len = filter_picker_choices(choices, query).len();
                    if up {
                        *cursor = cursor.saturating_sub(1);
                    } else if *cursor + 1 < len {
                        *cursor += 1;
                    }
                }
                ModalState::ResumePicker { sessions, cursor } => {
                    if up {
                        *cursor = cursor.saturating_sub(1);
                    } else if *cursor + 1 < sessions.len() {
                        *cursor += 1;
                    }
                }
                ModalState::McpToolsBrowser {
                    server_name,
                    query,
                    filter,
                    cursor,
                } => {
                    let s_name = server_name.clone();
                    let q = query.clone();
                    let flt = *filter;
                    let cur = *cursor;
                    let len = self.filtered_mcp_tools(&s_name, &q, flt).len();
                    if let Some(ModalState::McpToolsBrowser { cursor, .. }) = &mut self.modal {
                        if up {
                            *cursor = cur.saturating_sub(1);
                        } else if cur + 1 < len {
                            *cursor = cur + 1;
                        }
                    }
                }
                _ => {}
            }
            return;
        }

        // 2. Slash / @file popup
        if rect_contains(self.hit_map.slash_popup, col, row) {
            let s_len = self.current_slash_suggestions().len();
            let len = if s_len > 0 {
                s_len
            } else {
                self.current_at_file_suggestions().len()
            };
            if up {
                self.slash_selected_idx = self.slash_selected_idx.saturating_sub(1);
            } else if self.slash_selected_idx + 1 < len {
                self.slash_selected_idx += 1;
            }
            return;
        }

        // 3. Sidebar hover scroll
        if rect_contains(self.hit_map.sidebar, col, row) {
            let max_rows = self.sidebar_rows().len();
            if up {
                self.sidebar_cursor = self.sidebar_cursor.saturating_sub(1);
            } else if self.sidebar_cursor + 1 < max_rows {
                self.sidebar_cursor += 1;
            }
            return;
        }

        // 4. Inspector hover scroll
        if rect_contains(self.hit_map.inspector, col, row) {
            let step = match self.inspector_tab {
                InspectorTab::HooksCredits | InspectorTab::Log => 3,
                _ => 1,
            };
            let max_len = match self.inspector_tab {
                InspectorTab::Agent => self.agent_inspector_entries().len(),
                InspectorTab::Skills => self.skills_inspector_entries().len(),
                InspectorTab::Mcp => self.merged_mcp_rows().len(),
                InspectorTab::HooksCredits | InspectorTab::Log => usize::MAX,
            };
            if up {
                self.inspector_cursor = self.inspector_cursor.saturating_sub(step);
            } else if self.inspector_cursor.saturating_add(step) < max_len {
                self.inspector_cursor = self.inspector_cursor.saturating_add(step);
            }
            return;
        }

        // 5. Center pane hover scroll
        match self.center_tab {
            CenterTab::Chat => {
                if let Some(eid) = self.active_env_id.clone()
                    && let Some(st) = self.sessions.get_state_mut(&eid)
                {
                    if up {
                        st.scroll_up(3);
                    } else {
                        st.scroll_down(3);
                    }
                }
            }
            CenterTab::Git => {
                if rect_contains(self.hit_map.git_list, col, row) {
                    let list_len = match self.git_view.sub_tab {
                        GitSubTab::Changes => self.git_view.snapshot.changed_files.len(),
                        GitSubTab::Branches => self.git_view.snapshot.branches.len(),
                        GitSubTab::Commits => self.git_view.snapshot.commits.len(),
                    };
                    if up && self.git_view.cursor > 0 {
                        self.git_view.cursor -= 1;
                        self.request_selected_git_diff_async();
                    } else if !up && self.git_view.cursor + 1 < list_len {
                        self.git_view.cursor += 1;
                        self.request_selected_git_diff_async();
                    }
                } else {
                    if up {
                        self.git_view.diff_scroll = self.git_view.diff_scroll.saturating_sub(3);
                    } else {
                        self.git_view.diff_scroll = (self.git_view.diff_scroll + 3)
                            .min(self.git_view.diff_max_scroll);
                    }
                }
            }
            CenterTab::Term => {
                if let Some(eid) = self.active_env_id.clone()
                    && let Some(pty) = self.ptys.get_mut(&eid)
                {
                    if pty.in_alternate_screen() {
                        pty.send_scroll_fallback(up);
                    } else {
                        pty.scroll_history(if up { 4 } else { -4 });
                    }
                }
            }
        }
    }

    fn handle_mouse_left_click(&mut self, col: u16, row: u16) {
        // 1. Modal clicks (click outside closes, click inside list selects/confirms)
        if self.modal.is_some() {
            if !rect_contains(self.hit_map.modal, col, row) {
                self.modal = None;
                return;
            }
            for (f_rect, ft) in self.hit_map.mcp_filter_tabs.clone() {
                if rect_contains(Some(f_rect), col, row) {
                    if let Some(ModalState::McpToolsBrowser { filter, cursor, .. }) =
                        &mut self.modal
                    {
                        *filter = ft;
                        *cursor = 0;
                    }
                    return;
                }
            }
            if let Some(list_rect) = self.hit_map.modal_list
                && rect_contains(Some(list_rect), col, row)
            {
                let rel_idx = ((row - list_rect.y) / 2) as usize;
                let visible_items = ((list_rect.height / 2) as usize).max(1);
                if let Some(ModalState::ProjectPicker { query, cursor }) = self.modal.clone() {
                    let items = self.filtered_project_picker_items(&query);
                    if !items.is_empty() {
                        let sel = cursor.min(items.len() - 1);
                        let offset = if sel >= visible_items {
                            sel + 1 - visible_items
                        } else {
                            0
                        };
                        let idx = offset + rel_idx;
                        if let Some(item) = items.get(idx).cloned()
                            && self.activate_project_picker_item(item)
                        {
                            self.modal = None;
                        }
                    }
                    return;
                }
                let clicked_idx = rel_idx;
                let mut confirm = false;
                if let Some(m) = &mut self.modal {
                    match m {
                        ModalState::WorktreePalette { cursor, .. }
                        | ModalState::SearchablePicker { cursor, .. }
                        | ModalState::ResumePicker { cursor, .. }
                        | ModalState::McpToolsBrowser { cursor, .. } => {
                            if *cursor == clicked_idx {
                                confirm = true;
                            } else {
                                *cursor = clicked_idx;
                            }
                        }
                        _ => {}
                    }
                }
                if confirm {
                    self.handle_modal_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                }
            }
            return;
        }

        // 2. Top Bar project switcher & view tabs (`Chat` / `Git` / `Term`)
        if rect_contains(self.hit_map.top_project_btn, col, row) {
            self.open_project_picker();
            return;
        }
        for (rect, tab) in self.hit_map.top_tabs.clone() {
            if rect_contains(Some(rect), col, row) {
                self.set_center_tab(tab);
                return;
            }
        }

        // 3. Slash `/` or `@file` popup items
        if let Some(popup) = self.hit_map.slash_popup
            && rect_contains(Some(popup), col, row)
        {
            if row > popup.y && row + 1 < popup.y + popup.height {
                let rel_row = (row - popup.y - 1) as usize;
                let suggestions = self.current_slash_suggestions();
                if !suggestions.is_empty() {
                    let visible_rows = suggestions.len().min(10);
                    let sel = self
                        .slash_selected_idx
                        .min(suggestions.len().saturating_sub(1));
                    let offset = if sel >= visible_rows {
                        sel + 1 - visible_rows
                    } else {
                        0
                    };
                    let idx = offset + rel_row;
                    if let Some(chosen) = suggestions.get(idx).cloned() {
                        self.focus = FocusArea::Input;
                        self.slash_selected_idx = 0;
                        if chosen.execute_on_enter {
                            self.input.set_text(String::new());
                            self.submit_input(chosen.cmd);
                        } else {
                            self.input.set_text(chosen.cmd);
                        }
                    }
                } else {
                    let files = self.current_at_file_suggestions();
                    if let Some(chosen_file) = files.get(rel_row).cloned() {
                        self.focus = FocusArea::Input;
                        self.complete_at_file(&chosen_file);
                    }
                }
            }
            return;
        }

        // 4. Sidebar Projects & Environments tree
        if rect_contains(self.hit_map.sidebar, col, row) {
            self.focus = FocusArea::Sidebar;
            if rect_contains(self.hit_map.sidebar_search_clear_btn, col, row) {
                self.sidebar_filter.clear();
                self.sidebar_filter_active = false;
                self.sidebar_cursor = 0;
                return;
            }
            if rect_contains(self.hit_map.sidebar_search_box, col, row) {
                self.sidebar_filter_active = true;
                return;
            }
            self.sidebar_filter_active = false;
            if rect_contains(self.hit_map.sidebar_add_project_btn, col, row) {
                self.open_project_picker();
                return;
            }
            if rect_contains(self.hit_map.sidebar_add_env_btn, col, row) {
                if let Some(pi) = self.active_project_idx() {
                    let pname = self.manifest.projects[pi].name.clone();
                    self.modal = Some(ModalState::NewEnvironment {
                        project_idx: pi,
                        project_name: pname,
                        name: String::new(),
                        branch: String::new(),
                        is_worktree: true,
                        open_term: false,
                        field: 0,
                    });
                }
                return;
            }
            for (r, srow) in self.hit_map.sidebar_rows.clone() {
                if rect_contains(Some(r), col, row) {
                    match srow {
                        SidebarRow::ProjectHeader { project_idx } => {
                            // Clicking near the right edge (`+`) opens New Environment modal for that project
                            if col + 3 >= r.x + r.width {
                                let pname = self.manifest.projects[project_idx].name.clone();
                                self.modal = Some(ModalState::NewEnvironment {
                                    project_idx,
                                    project_name: pname,
                                    name: String::new(),
                                    branch: String::new(),
                                    is_worktree: true,
                                    open_term: false,
                                    field: 0,
                                });
                            } else if let Some(p) = self.manifest.projects.get_mut(project_idx) {
                                p.collapsed = !p.collapsed;
                                self.save_workspace_state();
                            }
                        }
                        SidebarRow::EnvItem {
                            project_idx,
                            env_idx,
                        } => {
                            self.switch_to_env(project_idx, env_idx, true);
                        }
                    }
                    return;
                }
            }
            return;
        }

        // 5. Right Inspector drawer: click focuses Inspector, switches tab, or selects/activates item
        if rect_contains(self.hit_map.inspector, col, row) {
            self.focus = FocusArea::Inspector;
            for (t_rect, tab) in self.hit_map.inspector_tabs.clone() {
                if rect_contains(Some(t_rect), col, row) {
                    self.inspector_tab = tab;
                    self.inspector_cursor = 0;
                    return;
                }
            }
            if let Some(body) = self.hit_map.inspector_body
                && rect_contains(Some(body), col, row)
                && matches!(
                    self.inspector_tab,
                    InspectorTab::Agent | InspectorTab::Skills | InspectorTab::Mcp
                )
            {
                let rel_y = row - body.y;
                let offset = if self.inspector_tab == InspectorTab::Skills {
                    rel_y.saturating_sub(1)
                } else {
                    rel_y
                };
                let idx = (offset / 2) as usize;
                if self.inspector_cursor == idx {
                    self.activate_inspector_item(KeyCode::Enter);
                } else {
                    self.inspector_cursor = idx;
                }
            }
            return;
        }

        // 6. Center views
        match self.center_tab {
            CenterTab::Chat => {
                if rect_contains(self.hit_map.chat_new_btn, col, row) {
                    self.execute_local_command(LocalCommand::NewChatTab(None));
                    return;
                }
                for (r, cid) in self.hit_map.chat_close_btns.clone() {
                    if rect_contains(Some(r), col, row) {
                        if let Some(eid) = self.active_env_id.clone() {
                            self.sessions.close_chat_tab(&eid, cid);
                            self.save_workspace_state();
                        }
                        return;
                    }
                }
                for (r, cid) in self.hit_map.chat_tabs.clone() {
                    if rect_contains(Some(r), col, row) {
                        if let Some((eid, cwd)) = self.active_env_ctx() {
                            if self.sessions.select_chat_tab(&eid, cid) {
                                self.sessions.start_or_ensure_actor(&eid, &cwd, &self.config, None, None, None);
                                self.save_workspace_state();
                            }
                        }
                        return;
                    }
                }
                if rect_contains(self.hit_map.chat_jump_bottom_btn, col, row) {
                    if let Some(eid) = self.active_env_id.clone()
                        && let Some(st) = self.sessions.get_state_mut(&eid)
                    {
                        st.scroll_to_bottom();
                    }
                    return;
                }
                if let Some(perm_r) = self.hit_map.permission_card
                    && rect_contains(Some(perm_r), col, row)
                {
                    let inner_y = row.saturating_sub(perm_r.y + 1);
                    if (1..=3).contains(&inner_y) {
                        let choice = match inner_y {
                            1 => PermissionChoice::AllowOnce,
                            2 => PermissionChoice::AllowAlways,
                            _ => PermissionChoice::Deny,
                        };
                        self.answer_permission(choice);
                    }
                    return;
                }
                if rect_contains(self.hit_map.input_box, col, row) {
                    self.focus = FocusArea::Input;
                    return;
                }
                if rect_contains(self.hit_map.chat_transcript, col, row) {
                    self.focus = FocusArea::ChatStream;
                    return;
                }
            }
            CenterTab::Git => {
                self.focus = FocusArea::GitPane;
                for (st_rect, st) in self.hit_map.git_subtabs.clone() {
                    if rect_contains(Some(st_rect), col, row) {
                        self.git_view.sub_tab = st;
                        self.git_view.cursor = 0;
                        self.git_view.diff_focused = false;
                        self.request_selected_git_diff_async();
                        return;
                    }
                }
                if let Some(list_r) = self.hit_map.git_list
                    && rect_contains(Some(list_r), col, row)
                {
                    self.git_view.diff_focused = false;
                    let row_h = match self.git_view.sub_tab {
                        GitSubTab::Changes => 1,
                        GitSubTab::Branches | GitSubTab::Commits => 2,
                    };
                    let idx = ((row - list_r.y) / row_h) as usize;
                    let len = match self.git_view.sub_tab {
                        GitSubTab::Changes => self.git_view.snapshot.changed_files.len(),
                        GitSubTab::Branches => self.git_view.snapshot.branches.len(),
                        GitSubTab::Commits => self.git_view.snapshot.commits.len(),
                    };
                    if idx < len {
                        self.git_view.cursor = idx;
                        self.request_selected_git_diff_async();
                    }
                    return;
                }
                if rect_contains(self.hit_map.git_diff, col, row) {
                    self.git_view.diff_focused = true;
                }
            }
            CenterTab::Term => {
                if rect_contains(self.hit_map.term_new_btn, col, row) {
                    self.execute_local_command(LocalCommand::NewTermTab(None));
                    return;
                }
                for (r, tid) in self.hit_map.term_close_btns.clone() {
                    if rect_contains(Some(r), col, row) {
                        if let Some(eid) = self.active_env_id.clone() {
                            self.ptys.close_tab(&eid, tid);
                            self.save_workspace_state();
                        }
                        return;
                    }
                }
                for (r, tid) in self.hit_map.term_tabs.clone() {
                    if rect_contains(Some(r), col, row) {
                        if let Some(eid) = self.active_env_id.clone() {
                            self.ptys.select_tab(&eid, tid);
                            self.focus = FocusArea::TermPane;
                            self.save_workspace_state();
                        }
                        return;
                    }
                }
                if rect_contains(self.hit_map.term_pane, col, row) {
                    self.focus = FocusArea::TermPane;
                }
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::ALT)
            && matches!(key.code, KeyCode::Char('m') | KeyCode::Char('M'))
        {
            self.toggle_mouse_capture();
            return;
        }
        if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
            self.selection = None;
        }
        if self.context_menu.is_some() {
            self.handle_context_menu_key(key);
            return;
        }
        if self.modal.is_some() {
            self.handle_modal_key(key);
            return;
        }

        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);

        // Universal view-switching shortcuts (work everywhere: Chat Input, Git, live PTY Term, Sidebar, Inspector)
        if self.handle_center_tab_shortcut(key) {
            self.sidebar_filter_active = false;
            return;
        }

        // Live PTY focus: route remaining keys directly to shell
        if self.focus == FocusArea::TermPane && self.center_tab == CenterTab::Term {
            if key.code == KeyCode::F(1) {
                self.modal = Some(ModalState::Help { scroll: 0 });
                return;
            }
            if shift && key.code == KeyCode::PageUp {
                if let Some(eid) = self.active_env_id.as_deref()
                    && let Some(pty) = self.ptys.get(eid)
                {
                    pty.scroll_history(12);
                }
                return;
            }
            if shift && key.code == KeyCode::PageDown {
                if let Some(eid) = self.active_env_id.as_deref()
                    && let Some(pty) = self.ptys.get(eid)
                {
                    pty.scroll_history(-12);
                }
                return;
            }
            if let Some(eid) = self.active_env_id.clone()
                && let Some(pty) = self.ptys.get_mut(&eid)
            {
                pty.send_key(key);
            }
            return;
        }

        // Global Claude Code shortcuts (work everywhere, including while typing!)
        if ctrl && key.code == KeyCode::Char('q') {
            self.should_quit = true;
            return;
        }
        if ctrl && key.code == KeyCode::Char('c') && self.focus != FocusArea::Input {
            self.should_quit = true;
            return;
        }
        if key.code == KeyCode::F(1) {
            self.modal = Some(ModalState::Help { scroll: 0 });
            return;
        }
        if ctrl && key.code == KeyCode::Char('p') {
            self.open_project_picker();
            return;
        }
        if ctrl && key.code == KeyCode::Char('k') {
            self.modal = Some(ModalState::WorktreePalette {
                query: String::new(),
                cursor: 0,
                open_term: false,
            });
            return;
        }
        if self.focus == FocusArea::Sidebar && self.sidebar_filter_active {
            self.handle_sidebar_key(key);
            return;
        }
        if ctrl && key.code == KeyCode::Char('o') {
            self.toggle_thoughts_and_details();
            return;
        }
        if ctrl && key.code == KeyCode::Char('b') {
            self.show_sidebar = !self.show_sidebar;
            if !self.show_sidebar && self.focus == FocusArea::Sidebar {
                self.focus = FocusArea::Input;
            }
            return;
        }
        if ctrl && key.code == KeyCode::Char('i') {
            self.show_inspector = !self.show_inspector;
            if self.show_inspector {
                self.focus = FocusArea::Inspector;
            } else if self.focus == FocusArea::Inspector {
                self.focus = FocusArea::Input;
            }
            return;
        }
        if ctrl && key.code == KeyCode::Char('w') {
            self.show_sidebar = true;
            self.focus = FocusArea::Sidebar;
            return;
        }
        if ctrl && key.code == KeyCode::Char('r') {
            if let Some((eid, cwd)) = self.active_env_ctx() {
                self.sessions.restart_session(&eid, &cwd, &self.config, None, None, None);
                self.set_toast("Restarted kiro-cli acp session", false);
            }
            return;
        }
        if alt {
            match key.code {
                KeyCode::Char('y') => {
                    self.answer_permission(PermissionChoice::AllowOnce);
                    return;
                }
                KeyCode::Char('a') => {
                    self.answer_permission(PermissionChoice::AllowAlways);
                    return;
                }
                KeyCode::Char('n') => {
                    self.answer_permission(PermissionChoice::Deny);
                    return;
                }
                // Keyboard sidebar resizing: Alt+[ / Alt+] for Left Worktree sidebar,
                // Alt+- / Alt+= for Right MCP/Agents Inspector!
                KeyCode::Char('[') => {
                    self.show_sidebar = true;
                    self.sidebar_width = self.sidebar_width.saturating_sub(3).clamp(18, 80);
                    return;
                }
                KeyCode::Char(']') => {
                    self.show_sidebar = true;
                    self.sidebar_width = (self.sidebar_width + 3).clamp(18, 80);
                    return;
                }
                KeyCode::Char('-') | KeyCode::Char('_') => {
                    self.show_inspector = true;
                    self.inspector_width = self.inspector_width.saturating_sub(4).clamp(26, 84);
                    return;
                }
                KeyCode::Char('=') | KeyCode::Char('+') => {
                    self.show_inspector = true;
                    self.inspector_width = (self.inspector_width + 4).clamp(26, 84);
                    return;
                }
                _ => {}
            }
        }

        // Claude Code style: when a Permission Card is waiting on the active worktree,
        // `↑`/`↓` + `Enter`, `1`/`2`/`3`, or `Esc` resolve it directly without switching focus!
        if self.center_tab == CenterTab::Chat && self.active_has_pending_permission() {
            match key.code {
                KeyCode::Up => {
                    self.perm_cursor = self.perm_cursor.saturating_sub(1);
                    return;
                }
                KeyCode::Down => {
                    self.perm_cursor = (self.perm_cursor + 1).min(2);
                    return;
                }
                KeyCode::Char('1') | KeyCode::Char('y') if self.input.is_empty() => {
                    self.answer_permission(PermissionChoice::AllowOnce);
                    return;
                }
                KeyCode::Char('2') | KeyCode::Char('a') if self.input.is_empty() => {
                    self.answer_permission(PermissionChoice::AllowAlways);
                    return;
                }
                KeyCode::Char('3') | KeyCode::Char('n') | KeyCode::Esc if self.input.is_empty() => {
                    self.answer_permission(PermissionChoice::Deny);
                    return;
                }
                KeyCode::Enter if self.input.is_empty() => {
                    let choice = match self.perm_cursor {
                        0 => PermissionChoice::AllowOnce,
                        1 => PermissionChoice::AllowAlways,
                        _ => PermissionChoice::Deny,
                    };
                    self.answer_permission(choice);
                    return;
                }
                _ => {}
            }
        }

        if self.focus == FocusArea::Input {
            self.handle_input_key(key);
            return;
        }

        // Navigation mode keys
        match key.code {
            KeyCode::F(2) => {
                match self.focus {
                    FocusArea::Sidebar => {
                        let rows = self.sidebar_rows();
                        if let Some(row) = rows.get(self.sidebar_cursor).copied() {
                            match row {
                                SidebarRow::ProjectHeader { project_idx } => {
                                    let cur = self.manifest.projects[project_idx].name.clone();
                                    self.modal = Some(ModalState::RenameItem {
                                        target: RenameTarget::Project(project_idx),
                                        label: "Project".into(),
                                        value: cur,
                                    });
                                }
                                SidebarRow::EnvItem {
                                    project_idx,
                                    env_idx,
                                } => {
                                    let cur = self.manifest.projects[project_idx].environments
                                        [env_idx]
                                        .name
                                        .clone();
                                    self.modal = Some(ModalState::RenameItem {
                                        target: RenameTarget::Environment(project_idx, env_idx),
                                        label: "Environment".into(),
                                        value: cur,
                                    });
                                }
                            }
                        }
                    }
                    FocusArea::TermPane => {
                        if let Some(eid) = self.active_env_id.clone()
                            && let Some(tid) = self.ptys.active_tab_id(&eid)
                        {
                            let cur = self
                                .ptys
                                .tabs_for_env(&eid)
                                .iter()
                                .find(|t| t.id == tid)
                                .map(|t| t.title.clone())
                                .unwrap_or_default();
                            self.modal = Some(ModalState::RenameItem {
                                target: RenameTarget::TermTab {
                                    env_id: eid,
                                    term_id: tid,
                                },
                                label: "Terminal Tab".into(),
                                value: cur,
                            });
                        }
                    }
                    _ => {
                        if let Some(eid) = self.active_env_id.clone()
                            && let Some(cid) = self.sessions.active_tab_id(&eid)
                        {
                            let cur = self
                                .sessions
                                .tabs_for_env(&eid)
                                .iter()
                                .find(|t| t.id == cid)
                                .map(|t| t.title.clone())
                                .unwrap_or_default();
                            self.modal = Some(ModalState::RenameItem {
                                target: RenameTarget::ChatTab {
                                    env_id: eid,
                                    chat_id: cid,
                                },
                                label: "Chat Tab".into(),
                                value: cur,
                            });
                        }
                    }
                }
                return;
            }
            KeyCode::Char('q') => {
                self.should_quit = true;
                return;
            }
            KeyCode::Char('?') => {
                self.modal = Some(ModalState::Help { scroll: 0 });
                return;
            }
            KeyCode::Char('[') => {
                self.show_sidebar = !self.show_sidebar;
                return;
            }
            KeyCode::Char(']') => {
                self.show_inspector = !self.show_inspector;
                return;
            }
            KeyCode::Tab => {
                self.cycle_focus(true);
                return;
            }
            KeyCode::BackTab => {
                self.cycle_focus(false);
                return;
            }
            KeyCode::Char('T') => {
                if let Some(wt) = self.active_worktree() {
                    self.pending_suspend_shell = Some(wt.path.clone());
                }
                return;
            }
            KeyCode::Esc => {
                if self.toast.is_some() {
                    self.toast = None;
                } else if self.focus == FocusArea::Inspector {
                    self.show_inspector = false;
                    self.focus = FocusArea::Input;
                } else if self.center_tab != CenterTab::Chat {
                    self.set_center_tab(CenterTab::Chat);
                } else {
                    self.focus = FocusArea::Input;
                }
                return;
            }
            _ => {}
        }

        match self.focus {
            FocusArea::Sidebar => self.handle_sidebar_key(key),
            FocusArea::ChatStream => self.handle_chat_stream_key(key),
            FocusArea::GitPane => self.handle_git_key(key),
            FocusArea::TermPane => {}
            FocusArea::Inspector => self.handle_inspector_key(key),
            FocusArea::Input => {}
        }
    }

    fn active_has_pending_permission(&self) -> bool {
        self.active_env_id
            .as_deref()
            .and_then(|eid| self.sessions.get_state(eid))
            .map(|s| !s.pending_permissions.is_empty())
            .unwrap_or(false)
    }

    fn toggle_thoughts_and_details(&mut self) {
        if let Some(eid) = self.active_env_id.clone()
            && let Some(st) = self.sessions.get_state_mut(&eid)
        {
            let expanded = st.toggle_verbose_all();
            self.set_toast(
                if expanded {
                    "Expanded all Kiro thoughts & tool outputs (Ctrl+O)"
                } else {
                    "Compact mode for finished thoughts & tool outputs (Ctrl+O)"
                },
                false,
            );
        }
    }

    fn handle_center_tab_shortcut(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);

        if ctrl {
            match key.code {
                KeyCode::Char('g') | KeyCode::Char('G') => {
                    self.toggle_center_tab(CenterTab::Git);
                    return true;
                }
                KeyCode::Char('t') | KeyCode::Char('T') => {
                    self.toggle_center_tab(CenterTab::Term);
                    return true;
                }
                KeyCode::Char(']') => {
                    self.set_center_tab(CenterTab::Chat);
                    return true;
                }
                KeyCode::Char('\\') | KeyCode::Tab | KeyCode::PageDown => {
                    self.cycle_center_tab(true);
                    return true;
                }
                KeyCode::BackTab | KeyCode::PageUp => {
                    self.cycle_center_tab(false);
                    return true;
                }
                KeyCode::Char('1') => {
                    self.set_center_tab(CenterTab::Chat);
                    return true;
                }
                KeyCode::Char('2') => {
                    self.set_center_tab(CenterTab::Git);
                    return true;
                }
                KeyCode::Char('3') => {
                    self.set_center_tab(CenterTab::Term);
                    return true;
                }
                _ => {}
            }
        }

        if alt {
            match key.code {
                KeyCode::Char('1') => {
                    self.set_center_tab(CenterTab::Chat);
                    return true;
                }
                KeyCode::Char('2') => {
                    self.set_center_tab(CenterTab::Git);
                    return true;
                }
                KeyCode::Char('3') => {
                    self.set_center_tab(CenterTab::Term);
                    return true;
                }
                _ => {}
            }
        }

        false
    }

    fn toggle_center_tab(&mut self, target: CenterTab) {
        if self.center_tab == target {
            self.set_center_tab(CenterTab::Chat);
        } else {
            self.set_center_tab(target);
        }
    }

    fn cycle_center_tab(&mut self, forward: bool) {
        let next = match (self.center_tab, forward) {
            (CenterTab::Chat, true) => CenterTab::Git,
            (CenterTab::Git, true) => CenterTab::Term,
            (CenterTab::Term, true) => CenterTab::Chat,
            (CenterTab::Chat, false) => CenterTab::Term,
            (CenterTab::Git, false) => CenterTab::Chat,
            (CenterTab::Term, false) => CenterTab::Git,
        };
        self.set_center_tab(next);
    }

    fn set_center_tab(&mut self, tab: CenterTab) {
        let was_term = self.center_tab == CenterTab::Term;
        self.center_tab = tab;
        match tab {
            CenterTab::Chat => {
                self.spawn_worktrees_refresh();
                self.focus = FocusArea::Input;
                if was_term {
                    self.set_toast("Chat (PTY keeps running in background)", false);
                }
            }
            CenterTab::Git => {
                self.spawn_git_view_refresh();
                self.focus = FocusArea::GitPane;
            }
            CenterTab::Term => {
                self.focus = FocusArea::TermPane;
            }
        }
    }

    fn cycle_focus(&mut self, forward: bool) {
        let mut order = Vec::new();
        if self.show_sidebar {
            order.push(FocusArea::Sidebar);
        }
        match self.center_tab {
            CenterTab::Chat => {
                order.push(FocusArea::ChatStream);
                order.push(FocusArea::Input);
            }
            CenterTab::Git => order.push(FocusArea::GitPane),
            CenterTab::Term => order.push(FocusArea::TermPane),
        }
        if self.show_inspector {
            order.push(FocusArea::Inspector);
        }
        if order.is_empty() {
            return;
        }
        let pos = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = if forward {
            (pos + 1) % order.len()
        } else {
            (pos + order.len() - 1) % order.len()
        };
        self.focus = order[next];
    }

    fn handle_input_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let suggestions = self.current_slash_suggestions();
        let at_files = if suggestions.is_empty() {
            self.current_at_file_suggestions()
        } else {
            Vec::new()
        };

        match key.code {
            KeyCode::Esc => {
                if !self.input.is_empty() && self.input.text().starts_with('/') {
                    self.input.set_text(String::new());
                    self.slash_selected_idx = 0;
                    return;
                }
                if let Some(eid) = self.active_env_id.clone()
                    && let Some(st) = self.sessions.get_state(&eid)
                    && st.status == SessionStatus::Running
                {
                    if let Some(eid) = self.active_env_id.clone() { self.sessions.cancel_turn(&eid); }
                    self.set_toast("Interrupted active turn", false);
                } else {
                    self.focus = FocusArea::ChatStream;
                }
            }
            KeyCode::PageUp => {
                if let Some(eid) = self.active_env_id.clone()
                    && let Some(st) = self.sessions.get_state_mut(&eid)
                {
                    st.scroll_up(12);
                }
            }
            KeyCode::PageDown => {
                if let Some(eid) = self.active_env_id.clone()
                    && let Some(st) = self.sessions.get_state_mut(&eid)
                {
                    st.scroll_down(12);
                }
            }
            KeyCode::Up if (alt || shift) && suggestions.is_empty() => {
                if let Some(eid) = self.active_env_id.clone()
                    && let Some(st) = self.sessions.get_state_mut(&eid)
                {
                    st.scroll_up(3);
                }
            }
            KeyCode::Down if (alt || shift) && suggestions.is_empty() => {
                if let Some(eid) = self.active_env_id.clone()
                    && let Some(st) = self.sessions.get_state_mut(&eid)
                {
                    st.scroll_down(3);
                }
            }
            KeyCode::Tab if !suggestions.is_empty() => {
                let idx = self.slash_selected_idx.min(suggestions.len() - 1);
                let chosen = &suggestions[idx];
                let fill = if chosen.cmd.ends_with(' ') {
                    chosen.cmd.clone()
                } else {
                    format!("{} ", chosen.cmd)
                };
                self.input.set_text(fill);
                self.slash_selected_idx = 0;
            }
            KeyCode::Tab if !at_files.is_empty() => {
                let idx = self.slash_selected_idx.min(at_files.len() - 1);
                let chosen = at_files[idx].clone();
                self.complete_at_file(&chosen);
            }
            KeyCode::BackTab => {
                if self.show_sidebar {
                    self.focus = FocusArea::Sidebar;
                } else {
                    self.focus = FocusArea::ChatStream;
                }
            }
            KeyCode::Up if !suggestions.is_empty() || !at_files.is_empty() => {
                self.slash_selected_idx = self.slash_selected_idx.saturating_sub(1);
            }
            KeyCode::Down if !suggestions.is_empty() => {
                if self.slash_selected_idx + 1 < suggestions.len() {
                    self.slash_selected_idx += 1;
                }
            }
            KeyCode::Down if !at_files.is_empty() => {
                if self.slash_selected_idx + 1 < at_files.len() {
                    self.slash_selected_idx += 1;
                }
            }
            KeyCode::Enter if alt || shift => {
                self.input.insert_newline();
            }
            KeyCode::Char('j') if ctrl => {
                self.input.insert_newline();
            }
            KeyCode::Enter if !at_files.is_empty() => {
                let idx = self.slash_selected_idx.min(at_files.len() - 1);
                let chosen = at_files[idx].clone();
                self.complete_at_file(&chosen);
            }
            // Claude Code style: pressing Enter while the `/` command palette is open
            // executes or completes the highlighted command instead of sending broken text to Kiro!
            KeyCode::Enter if !suggestions.is_empty() => {
                let idx = self.slash_selected_idx.min(suggestions.len() - 1);
                let chosen = suggestions[idx].clone();
                self.slash_selected_idx = 0;
                if chosen.execute_on_enter {
                    self.input.set_text(String::new());
                    self.submit_input(chosen.cmd);
                } else {
                    self.input.set_text(chosen.cmd);
                }
            }
            KeyCode::Enter => {
                let raw = self.input.take_and_record();
                self.slash_selected_idx = 0;
                if !raw.trim().is_empty() {
                    self.submit_input(raw);
                }
            }
            KeyCode::Backspace => {
                self.input.backspace();
                self.slash_selected_idx = 0;
            }
            KeyCode::Delete => self.input.delete_forward(),
            KeyCode::Left => self.input.move_left(),
            KeyCode::Right => self.input.move_right(),
            KeyCode::Home => self.input.move_home(),
            KeyCode::End => self.input.move_end(),
            KeyCode::Char('a') if ctrl => self.input.move_home(),
            KeyCode::Char('e') if ctrl => self.input.move_end(),
            KeyCode::Char('u') if ctrl => self.input.clear_line(),
            KeyCode::Char('c') if ctrl => {
                if self.input.is_empty() {
                    self.should_quit = true;
                } else {
                    self.input.set_text(String::new());
                }
            }
            KeyCode::Up => self.input.history_up(),
            KeyCode::Down => self.input.history_down(),
            KeyCode::Char(ch) if !ctrl => {
                self.input.insert_char(ch);
                self.slash_selected_idx = 0;
            }
            _ => {}
        }
    }

    fn submit_input(&mut self, raw: String) {
        let trimmed = raw.trim();
        if trimmed.starts_with('/') {
            let toks: Vec<&str> = trimmed.split_whitespace().collect();
            if toks.len() >= 2 {
                let head = toks[0].to_lowercase();
                let sub = toks[1];
                if matches!(head.as_str(), "/agent" | "/agents" | "/mode")
                    && self.cli_caps.has_subcommand("agent", sub)
                {
                    let mut args = vec!["agent".to_string()];
                    args.extend(toks[1..].iter().map(|s| (*s).to_string()));
                    if sub == "edit" {
                        self.run_interactive_cli_in_term(&args);
                    } else {
                        self.execute_local_command(LocalCommand::AgentCliSubcommand(
                            toks[1..].iter().map(|s| (*s).to_string()).collect(),
                        ));
                    }
                    return;
                }
                if head == "/mcp"
                    && !matches!(sub, "tools" | "toggle" | "status")
                    && self.cli_caps.has_subcommand("mcp", sub)
                {
                    self.execute_local_command(LocalCommand::McpCliSubcommand(
                        toks[1..].iter().map(|s| (*s).to_string()).collect(),
                    ));
                    return;
                }
            }
        }
        match parse_slash_command(&raw) {
            SlashParseResult::NotSlash => {
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    self.sessions.send_prompt(&eid, &cwd, &self.config, raw);
                }
            }
            SlashParseResult::ForwardToAcp(slash_raw) => {
                let toks: Vec<&str> = slash_raw.split_whitespace().collect();
                if let Some(&first) = toks.first() {
                    let is_remote_acp = self
                        .active_env_id
                        .as_deref()
                        .and_then(|eid| self.sessions.get_state(eid))
                        .map(|st| {
                            st.remote_commands
                                .iter()
                                .any(|rc| rc.name.eq_ignore_ascii_case(first))
                        })
                        .unwrap_or(false);
                    let bare = first.trim_start_matches('/');
                    if !is_remote_acp && self.cli_caps.find_command(bare).is_some() {
                        let mut args = vec![bare.to_string()];
                        args.extend(toks[1..].iter().map(|s| (*s).to_string()));
                        self.execute_local_command(LocalCommand::KiroCliInfo(args));
                        return;
                    }
                }
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    self.sessions.execute_remote_slash(&eid, &cwd, &self.config, slash_raw);
                }
            }
            SlashParseResult::Local(cmd) => self.execute_local_command(cmd),
        }
    }

    pub fn execute_local_command(&mut self, cmd: LocalCommand) {
        match cmd {
            LocalCommand::WorktreeOpenModal => {
                self.modal = Some(ModalState::WorktreePalette {
                    query: String::new(),
                    cursor: 0,
                    open_term: false,
                });
            }
            LocalCommand::WorktreeList => {
                let mut lines = vec!["Worktrees:".to_string()];
                let pi_opt = self.active_project_idx();
                for wt in &self.worktrees {
                    let st = pi_opt
                        .and_then(|pi| {
                            let ei = self.manifest.find_env_by_path(pi, &wt.path)?;
                            let eid = self.manifest.projects[pi].environments[ei].id.as_str();
                            self.sessions.get_state(eid)
                        })
                        .map(|s| {
                            format!(
                                "{} · {} · {:.3} cr",
                                s.status.label(),
                                s.current_agent,
                                s.session_credits
                            )
                        })
                        .unwrap_or_else(|| "idle".to_string());
                    lines.push(format!(
                        "  • {} ({}) — {}",
                        wt.display_name(),
                        wt.path.display(),
                        st
                    ));
                }
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    self.sessions.ensure_state(&eid, &cwd, self.config.engine)
                        .push_system(lines.join("\n"), false);
                }
            }
            LocalCommand::WorktreeSwitch { query } => {
                let q = query.to_lowercase();
                if let Some(idx) = self.worktrees.iter().position(|w| {
                    w.display_name().to_lowercase() == q
                        || w.display_name().to_lowercase().contains(&q)
                        || w.path.to_string_lossy().to_lowercase().contains(&q)
                }) {
                    self.switch_to_worktree_idx(idx, true);
                    self.set_toast(
                        format!("Switched to ⎇ {}", self.worktrees[idx].display_name()),
                        false,
                    );
                } else {
                    self.set_toast(format!("No worktree matching `{query}`"), true);
                }
            }
            LocalCommand::WorktreeCreateOrSwitch {
                name,
                from_base,
                open_term,
                carry_context,
            } => {
                self.create_or_switch_worktree(&name, from_base.as_deref(), open_term, carry_context);
            }
            LocalCommand::WorktreeRemove { target, force } => {
                let target_idx = if let Some(q) = target {
                    let ql = q.to_lowercase();
                    self.worktrees.iter().position(|w| {
                        w.display_name().to_lowercase() == ql
                            || w.display_name().to_lowercase().contains(&ql)
                    })
                } else {
                    Some(self.active_worktree_idx)
                };
                let Some(idx) = target_idx else {
                    self.set_toast("Target worktree not found", true);
                    return;
                };
                let wt = self.worktrees[idx].clone();
                if wt.is_main {
                    self.set_toast("Cannot remove the main repository worktree", true);
                    return;
                }
                if !force && wt.summary.is_dirty() {
                    let branch_label = wt.display_name();
                    self.modal = Some(ModalState::ConfirmDeleteWorktree {
                        path: wt.path,
                        branch_label,
                        is_dirty: true,
                    });
                } else {
                    self.perform_delete_worktree(&wt.path, force);
                }
            }
            LocalCommand::WorktreeTerm | LocalCommand::ViewTerm => {
                self.set_center_tab(CenterTab::Term);
            }
            LocalCommand::WorktreeDiff { base } => {
                self.set_center_tab(CenterTab::Git);
                if let Some(b) = base
                    && let Some(wt) = self.active_worktree().cloned()
                {
                    self.spawn_branch_diff(wt.path, b);
                }
            }
            LocalCommand::SwitchAgent(agent_opt) => {
                if let Some(agent_id) = agent_opt {
                    if let Some((eid, cwd)) = self.active_env_ctx() {
                        self.sessions.switch_agent(&eid, &cwd, &self.config, agent_id);
                    }
                } else {
                    self.open_agent_picker_modal();
                }
            }
            LocalCommand::AgentCliSubcommand(sub_args) => {
                let mut args = vec!["agent".to_string()];
                args.extend(sub_args);
                self.spawn_kiro_cli_subcommand(format!("kiro-cli {}", args.join(" ")), args, true);
            }
            LocalCommand::SwitchModel(model_opt) => {
                if let Some(model_val) = model_opt {
                    let cid = self
                        .find_config_id_for("model")
                        .unwrap_or_else(|| "model".to_string());
                    if let Some((eid, cwd)) = self.active_env_ctx() {
                        self.sessions.set_config_option(&eid, &cwd, &self.config, cid, model_val);
                    }
                } else {
                    self.open_config_picker_modal("model", "Select Model");
                }
            }
            LocalCommand::SwitchEffort(eff_opt) => {
                if let Some(eff_val) = eff_opt {
                    let cid = self
                        .find_config_id_for("effort")
                        .or_else(|| self.find_config_id_for("thought"))
                        .unwrap_or_else(|| "effort".to_string());
                    if let Some((eid, cwd)) = self.active_env_ctx() {
                        self.sessions.set_config_option(&eid, &cwd, &self.config, cid, eff_val);
                    }
                } else {
                    self.open_config_picker_modal("effort", "Select Thinking Effort");
                }
            }
            LocalCommand::ToggleAutopilot(explicit) => {
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    let cur = self
                        .sessions
                        .get_state(&eid)
                        .map(|s| s.autopilot)
                        .unwrap_or(true);
                    let next = explicit.unwrap_or(!cur);
                    let val = if next { "on" } else { "off" }.to_string();
                    if let Some(st) = self.sessions.get_state_mut(&eid) {
                        st.autopilot = next;
                    }
                    self.sessions.set_config_option(&eid, &cwd, &self.config, "autopilot".to_string(), val);
                    self.set_toast(
                        if next {
                            "⚡ Autopilot ON (tools run without confirmation)"
                        } else {
                            "🛡 Supervised ON (asks before file/shell actions)"
                        },
                        false,
                    );
                }
            }
            LocalCommand::OpenAllConfigOptions => {
                self.open_inspector_tab(InspectorTab::Agent);
            }
            LocalCommand::ToggleThoughts => self.toggle_thoughts_and_details(),
            LocalCommand::ToggleMouseCapture => self.toggle_mouse_capture(),
            LocalCommand::McpOpen => self.open_inspector_tab(InspectorTab::Mcp),
            LocalCommand::McpTools(srv_opt) => {
                self.open_mcp_tools_browser(srv_opt.as_deref());
            }
            LocalCommand::McpToggle(srv_name) => {
                self.toggle_mcp_by_name(&srv_name);
            }
            LocalCommand::McpCliSubcommand(sub_args) => {
                let mut args = vec!["mcp".to_string()];
                args.extend(sub_args);
                self.spawn_kiro_cli_subcommand(format!("kiro-cli {}", args.join(" ")), args, true);
            }
            LocalCommand::NewSession => {
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    self.sessions.start_fresh_session(&eid, &cwd, &self.config);
                    self.set_toast("Started new Kiro session", false);
                }
            }
            LocalCommand::ForkSession => {
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    self.sessions.fork_current_session(&eid, &cwd, &self.config);
                    self.set_toast("Forked current Kiro session", false);
                }
            }
            LocalCommand::RenameSession(title) => {
                if title.trim().is_empty() {
                    self.set_toast("Usage: `/rename <new session title>`", true);
                } else if let Some(eid) = self.active_env_id.clone() {
                    let trimmed = title.trim().to_string();
                    self.sessions.rename_current_session(&eid, trimmed.clone());
                    if let Some(cid) = self.sessions.active_tab_id(&eid) {
                        self.sessions.rename_chat_tab(&eid, cid, trimmed.clone());
                    }
                    self.save_workspace_state();
                    self.set_toast(format!("Renamed session to `{trimmed}`"), false);
                }
            }
            LocalCommand::RecapSession => {
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    self.sessions.recap_session(&eid, &cwd, &self.config);
                    self.set_toast("Generating session recap…", false);
                }
            }
            LocalCommand::ExportSession(path_opt) => {
                self.export_active_transcript(path_opt.as_deref());
            }
            LocalCommand::MemoryAction(args) => {
                let Some((eid, cwd)) = self.active_env_ctx() else {
                    return;
                };
                match args.first().map(String::as_str) {
                    Some("sync") => {
                        self.sessions.call_extension(
                            &eid,
                            &cwd,
                            &self.config,
                            "Memory Sync",
                            "_kiro/memory/sync",
                            serde_json::json!({}),
                        );
                    }
                    Some("add" | "create") if args.len() > 1 => {
                        let content = args[1..].join(" ");
                        self.sessions.call_extension(
                            &eid,
                            &cwd,
                            &self.config,
                            "Memory Created",
                            "_kiro/memory/create",
                            serde_json::json!({ "content": content }),
                        );
                    }
                    _ => {
                        self.sessions.call_extension(
                            &eid,
                            &cwd,
                            &self.config,
                            "Kiro Memories",
                            "_kiro/memory/list",
                            serde_json::json!({}),
                        );
                    }
                }
            }
            LocalCommand::WorkflowsList => {
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    self.sessions.call_extension(
                        &eid,
                        &cwd,
                        &self.config,
                        "Kiro Workflows",
                        "_kiro/workflow/list",
                        serde_json::json!({}),
                    );
                }
            }
            LocalCommand::PowersCli(sub_args) => {
                if sub_args.is_empty() {
                    let powers_summary = self
                        .active_env_id
                        .as_deref()
                        .and_then(|eid| self.sessions.get_state(eid))
                        .map(|s| {
                            if s.runtime_powers.is_empty() {
                                "No Kiro Powers currently installed.\n\nInstall one via `/powers install <name-or-path>`.".to_string()
                            } else {
                                s.runtime_powers
                                    .iter()
                                    .map(|p| format!("• {} — {}", p.name, p.description))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            }
                        })
                        .unwrap_or_else(|| "Session not started.".to_string());
                    self.modal = Some(ModalState::FileViewer {
                        title: "Kiro Powers".to_string(),
                        content: powers_summary,
                        scroll: 0,
                    });
                } else {
                    let mut args = vec!["powers".to_string()];
                    args.extend(sub_args);
                    self.spawn_kiro_cli_subcommand(
                        format!("kiro-cli {}", args.join(" ")),
                        args,
                        true,
                    );
                }
            }
            LocalCommand::SettingsCli(sub_args) => {
                let mut args = vec!["settings".to_string()];
                if sub_args.is_empty() {
                    args.push("list".to_string());
                } else {
                    args.extend(sub_args);
                }
                self.spawn_kiro_cli_subcommand(format!("kiro-cli {}", args.join(" ")), args, false);
            }
            LocalCommand::KiroCliInfo(args) => {
                let wants_help = args.iter().any(|a| a == "--help" || a == "-h");
                if !wants_help
                    && let Some(first) = args.first()
                    && CliCapabilities::is_interactive(first)
                {
                    self.run_interactive_cli_in_term(&args);
                } else {
                    self.spawn_kiro_cli_subcommand(
                        format!("kiro-cli {}", args.join(" ")),
                        args,
                        false,
                    );
                }
            }
            LocalCommand::KiroCliUpdate(sub_args) => {
                let mut args = vec!["update".to_string()];
                args.extend(sub_args);
                let is_check_only = args.iter().any(|a| a == "--check");
                self.spawn_kiro_cli_subcommand_inner(
                    format!("kiro-cli {}", args.join(" ")),
                    args,
                    false,
                    !is_check_only,
                );
            }
            LocalCommand::RefreshCliCapabilities => {
                self.set_toast("Scanning installed kiro-cli commands…", false);
                self.spawn_cli_discovery(true);
            }
            LocalCommand::ResizePane { target, cols } => {
                if target.starts_with("side") || target == "wt" || target == "left" {
                    self.show_sidebar = true;
                    self.sidebar_width = cols.clamp(18, 80);
                } else {
                    self.show_inspector = true;
                    self.inspector_width = cols.clamp(26, 84);
                }
            }
            LocalCommand::OpenSkills => self.open_inspector_tab(InspectorTab::Skills),
            LocalCommand::OpenCredits => self.open_inspector_tab(InspectorTab::HooksCredits),
            LocalCommand::OpenLogs => self.open_inspector_tab(InspectorTab::Log),
            LocalCommand::ProjectAdd { path, name } => {
                if let Some(p) = path {
                    self.add_project_path(&p, name);
                } else {
                    self.open_project_picker();
                }
            }
            LocalCommand::ProjectRename(new_name) => {
                if let Some(pi) = self.active_project_idx()
                    && !new_name.trim().is_empty()
                {
                    self.manifest.projects[pi].name = new_name.trim().to_string();
                    self.save_workspace_state();
                    self.set_toast(format!("Renamed project to `{}`", new_name.trim()), false);
                }
            }
            LocalCommand::ProjectRemove => {
                if let Some(pi) = self.active_project_idx() {
                    self.remove_project(pi);
                }
            }
            LocalCommand::EnvNew { name, is_worktree } => {
                let Some(pi) = self.active_project_idx() else {
                    return;
                };
                if let (Some(n), Some(is_wt)) = (name.clone(), is_worktree) {
                    self.create_environment(pi, &n, None, is_wt, false);
                } else {
                    let pname = self.manifest.projects[pi].name.clone();
                    self.modal = Some(ModalState::NewEnvironment {
                        project_idx: pi,
                        project_name: pname,
                        name: name.unwrap_or_default(),
                        branch: String::new(),
                        is_worktree: is_worktree.unwrap_or(true),
                        open_term: false,
                        field: 0,
                    });
                }
            }
            LocalCommand::EnvRename(new_name) => {
                if let Some((pi, ei)) = self.active_env_indices()
                    && !new_name.trim().is_empty()
                {
                    self.manifest.projects[pi].environments[ei].name = new_name.trim().to_string();
                    self.save_workspace_state();
                    self.set_toast(format!("Renamed environment to `{}`", new_name.trim()), false);
                }
            }
            LocalCommand::EnvRemove { force } => {
                if let Some((pi, ei)) = self.active_env_indices() {
                    self.remove_environment(pi, ei, force);
                }
            }
            LocalCommand::SaveWorkspaceState => {
                self.save_workspace_state();
                self.set_toast(
                    format!("Saved workspace state to {}", WorkspaceManifest::state_path().display()),
                    false,
                );
            }
            LocalCommand::ViewChat => self.set_center_tab(CenterTab::Chat),
            LocalCommand::NewChatTab(title) => {
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    let cid = self
                        .sessions
                        .create_chat_tab(&eid, &cwd, self.config.engine, title);
                    self.sessions
                        .start_or_ensure_actor(&eid, &cwd, &self.config, None, None, None);
                    self.set_center_tab(CenterTab::Chat);
                    self.save_workspace_state();
                    self.set_toast(format!("Opened new chat tab (#{cid})"), false);
                }
            }
            LocalCommand::RenameChatTab(title) => {
                if let Some(eid) = self.active_env_id.clone()
                    && let Some(cid) = self.sessions.active_tab_id(&eid)
                    && !title.trim().is_empty()
                {
                    self.sessions.rename_chat_tab(&eid, cid, title.clone());
                    self.save_workspace_state();
                    self.set_toast(format!("Renamed chat to `{}`", title.trim()), false);
                }
            }
            LocalCommand::CloseChatTab => {
                if let Some(eid) = self.active_env_id.clone()
                    && let Some(cid) = self.sessions.active_tab_id(&eid)
                {
                    self.sessions.close_chat_tab(&eid, cid);
                    self.save_workspace_state();
                }
            }
            LocalCommand::ViewGit => self.set_center_tab(CenterTab::Git),
            LocalCommand::NewTermTab(title) => {
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    match self.ptys.create_tab(&eid, &cwd, 24, 80, title) {
                        Ok(_) => {
                            self.set_center_tab(CenterTab::Term);
                            self.save_workspace_state();
                            self.set_toast("Opened new PTY terminal tab", false);
                        }
                        Err(e) => self.set_toast(format!("Failed to open PTY: {e:#}"), true),
                    }
                }
            }
            LocalCommand::RenameTermTab(title) => {
                if let Some(eid) = self.active_env_id.clone()
                    && let Some(tid) = self.ptys.active_tab_id(&eid)
                    && !title.trim().is_empty()
                {
                    self.ptys.rename_tab(&eid, tid, title.clone());
                    self.save_workspace_state();
                    self.set_toast(format!("Renamed terminal to `{}`", title.trim()), false);
                }
            }
            LocalCommand::CloseTermTab => {
                if let Some(eid) = self.active_env_id.clone()
                    && let Some(tid) = self.ptys.active_tab_id(&eid)
                {
                    self.ptys.close_tab(&eid, tid);
                    self.save_workspace_state();
                }
            }
            LocalCommand::RestartSession => {
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    self.sessions.restart_session(&eid, &cwd, &self.config, None, None, None);
                    self.set_toast("Session restarted", false);
                }
            }
            LocalCommand::StopSession => {
                if let Some(eid) = self.active_env_id.clone() {
                    self.sessions.stop_session(&eid);
                    self.set_toast("Session stopped", false);
                }
            }
            LocalCommand::ResumeSession(sid_opt) => {
                let Some((eid, cwd)) = self.active_env_ctx() else {
                    return;
                };
                if let Some(sid) = sid_opt {
                    self.sessions.resume_session(&eid, &cwd, &self.config, sid);
                } else {
                    self.sessions.request_session_list(&eid);
                    let list = self
                        .sessions
                        .get_state(&eid)
                        .map(|s| s.saved_sessions.clone())
                        .unwrap_or_default();
                    self.modal = Some(ModalState::ResumePicker {
                        sessions: list,
                        cursor: 0,
                    });
                }
            }
            LocalCommand::CompactSession => {
                if let Some(eid) = self.active_env_id.clone() {
                    self.sessions.compact_context(&eid);
                    self.set_toast("Requested context compaction", false);
                }
            }
            LocalCommand::ClearChat => {
                if let Some(eid) = self.active_env_id.clone()
                    && let Some(st) = self.sessions.get_state_mut(&eid)
                {
                    st.messages.clear();
                }
            }
            LocalCommand::ShowHelp => {
                self.modal = Some(ModalState::Help { scroll: 0 });
            }
        }
    }

    fn open_inspector_tab(&mut self, tab: InspectorTab) {
        self.show_inspector = true;
        self.inspector_tab = tab;
        self.inspector_cursor = 0;
        self.focus = FocusArea::Inspector;
    }

    fn open_agent_picker_modal(&mut self) {
        let mut choices = Vec::new();
        let st = self.active_env_id.as_deref().and_then(|eid| self.sessions.get_state(eid));
        let cur = st.map(|s| s.current_agent.as_str()).unwrap_or("");

        if let Some(s) = st {
            for m in &s.modes {
                choices.push(PickerChoice {
                    value: m.id.clone(),
                    name: m.name.clone(),
                    badge: m.source.clone(),
                    description: if m.description.is_empty() {
                        m.id.clone()
                    } else {
                        m.description.clone()
                    },
                    is_current: m.id == cur,
                });
            }
        }
        for af in &self.catalog.agents {
            if choices.iter().any(|c| c.value == af.name) {
                continue;
            }
            choices.push(PickerChoice {
                value: af.name.clone(),
                name: af.name.clone(),
                badge: af.scope.label().to_string(),
                description: af.description.clone(),
                is_current: af.name == cur,
            });
        }

        if choices.is_empty() {
            self.open_inspector_tab(InspectorTab::Agent);
            return;
        }
        let cursor = choices.iter().position(|c| c.is_current).unwrap_or(0);
        self.modal = Some(ModalState::SearchablePicker {
            title: "Select Kiro Agent / Mode".to_string(),
            config_id: None,
            query: String::new(),
            choices,
            cursor,
        });
    }

    fn open_config_picker_modal(&mut self, needle: &str, title: &str) {
        let Some(st) = self.active_env_id.as_deref().and_then(|eid| self.sessions.get_state(eid)) else {
            self.set_toast("Session is still initializing…", false);
            return;
        };
        let opt = st.config_options.iter().find(|o| {
            let id = o.id.to_lowercase();
            let cat = o.category.to_lowercase();
            id.contains(needle)
                || cat.contains(needle)
                || (needle == "effort" && (id.contains("thought") || id.contains("reason")))
        });

        let Some(opt) = opt else {
            if needle == "effort" {
                self.set_toast(
                    format!(
                        "Model `{}` has no separate effort selector — run `/model` to pick e.g. claude-sonnet-5.5 or claude-opus-5.5",
                        st.current_model
                    ),
                    false,
                );
            } else {
                self.open_inspector_tab(InspectorTab::Agent);
            }
            return;
        };

        let choices: Vec<PickerChoice> = opt
            .options
            .iter()
            .map(|c| {
                let mut badge_parts = Vec::new();
                if let Some(mult) = c.rate_multiplier {
                    badge_parts.push(format!("{mult}x cr"));
                }
                if !c.effort_levels.is_empty() {
                    badge_parts.push(format!("thinking/effort: {}", c.effort_levels.join("/")));
                }
                PickerChoice {
                    value: c.value.clone(),
                    name: c.name.clone(),
                    badge: badge_parts.join(" · "),
                    description: c.description.clone(),
                    is_current: c.value == opt.current_value,
                }
            })
            .collect();

        let cursor = choices.iter().position(|c| c.is_current).unwrap_or(0);
        self.modal = Some(ModalState::SearchablePicker {
            title: title.to_string(),
            config_id: Some(opt.id.clone()),
            query: String::new(),
            choices,
            cursor,
        });
    }

    /// Items for `/wt` interactive WorktreePalette: `(is_create_new, branch_or_name, subtitle)`.
    pub fn filtered_worktree_palette_items(&self, query: &str) -> Vec<(bool, String, String)> {
        let q = query.trim();
        let ql = q.to_lowercase();
        let mut out = Vec::new();

        for wt in &self.worktrees {
            let name = wt.display_name();
            if ql.is_empty()
                || name.to_lowercase().contains(&ql)
                || wt.path.to_string_lossy().to_lowercase().contains(&ql)
            {
                let st_note = self
                    .active_project_idx()
                    .and_then(|pi| {
                        let ei = self.manifest.find_env_by_path(pi, &wt.path)?;
                        let eid = self.manifest.projects[pi].environments[ei].id.as_str();
                        self.sessions.get_state(eid)
                    })
                    .map(|s| format!("{} · {} · {:.3}cr", s.status.label(), s.current_agent, s.session_credits))
                    .unwrap_or_else(|| "not started".to_string());
                out.push((
                    false,
                    name,
                    format!("{}  ({st_note})", wt.path.display()),
                ));
            }
        }

        if !q.is_empty()
            && !self
                .worktrees
                .iter()
                .any(|w| w.display_name().eq_ignore_ascii_case(q))
        {
            let target = self.config.render_worktree_path(&self.main_repo_root, q);
            out.push((
                true,
                q.to_string(),
                format!("Create new worktree at {}", target.display()),
            ));
        }

        out
    }

    fn create_or_switch_worktree(
        &mut self,
        branch: &str,
        base: Option<&str>,
        open_term: bool,
        carry_context: bool,
    ) {
        if let Some(existing_idx) = self
            .worktrees
            .iter()
            .position(|w| w.branch.as_deref() == Some(branch) || w.display_name() == branch)
        {
            self.switch_to_worktree_idx(existing_idx, true);
            if open_term {
                self.set_center_tab(CenterTab::Term);
            }
            self.set_toast(format!("Switched to ⎇ `{branch}`"), false);
            return;
        }

        let handoff = if carry_context {
            self.capture_handoff_snippet()
        } else {
            None
        };

        match create_worktree(&self.main_repo_root, &self.config, branch, base) {
            Ok((new_path, hook_notes)) => {
                if let Ok(fast) = list_worktrees_fast(&self.main_repo_root) {
                    self.worktrees = fast;
                }
                if let Some(pi) = self.active_project_idx()
                    && self.manifest.reconcile_worktrees(
                        pi,
                        &self.worktrees,
                        self.active_env_id.as_deref(),
                    )
                {
                    self.save_workspace_state();
                }
                if self.worktrees.len() > 1 {
                    self.show_sidebar = true;
                }
                if let Some(idx) = self.worktrees.iter().position(|w| w.path == new_path) {
                    self.switch_to_worktree_idx(idx, true);
                }
                self.spawn_worktrees_refresh();

                let note_suffix = if hook_notes.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", hook_notes.join(", "))
                };
                if let Some(eid) = self.active_env_id.clone() {
                    if let Some(st) = self.sessions.get_state_mut(&eid) {
                        st.push_system(
                            format!(
                                "Created worktree `{branch}` at {}{note_suffix}",
                                new_path.display()
                            ),
                            false,
                        );
                    }
                    if open_term {
                        let _ = self.ptys.ensure_for_env(&eid, &new_path, 24, 80);
                    }
                }
                if let Some(snippet) = handoff {
                    self.input
                        .set_text(format!("Context from previous worktree:\n{snippet}\n\n"));
                }
                if open_term {
                    self.set_center_tab(CenterTab::Term);
                } else {
                    self.set_center_tab(CenterTab::Chat);
                }
                self.save_workspace_state();
                self.set_toast(format!("Worktree `{branch}` ready & Kiro started"), false);
            }
            Err(err) => {
                self.set_toast(format!("{err:#}"), true);
            }
        }
    }

    fn capture_handoff_snippet(&self) -> Option<String> {
        let env = self.active_env()?;
        let st = self.sessions.get_state(&env.id)?;
        let last_user = st.messages.iter().rev().find_map(|m| match m {
            ChatItem::User { text, .. } => Some(text.clone()),
            _ => None,
        })?;
        Some(format!(
            "[From branch `{}`]: {}",
            env.branch,
            last_user.chars().take(300).collect::<String>()
        ))
    }

    fn perform_delete_worktree(&mut self, target_path: &Path, force: bool) {
        if let Some(pi) = self.active_project_idx()
            && let Some(ei) = self.manifest.find_env_by_path(pi, target_path)
            && self.manifest.projects[pi].environments.len() > 1
        {
            let env_id = self.manifest.projects[pi].environments[ei].id.clone();
            let env_name = self.manifest.projects[pi].environments[ei].name.clone();
            self.sessions.stop_all_for_env(&env_id);
            self.ptys.remove_env(&env_id);
            match remove_worktree(&self.main_repo_root, target_path, force) {
                Ok(()) => {
                    self.sessions.remove_env_sessions(&env_id);
                    self.manifest.projects[pi].environments.remove(ei);
                    if let Ok(fast) = list_worktrees_fast(&self.main_repo_root) {
                        self.worktrees = fast;
                    }
                    let next_ei = ei.min(self.manifest.projects[pi].environments.len() - 1);
                    self.switch_to_env(pi, next_ei, false);
                    self.spawn_worktrees_refresh();
                    self.save_workspace_state();
                    self.set_toast(format!("Removed worktree `{env_name}`"), false);
                }
                Err(err) => {
                    self.set_toast(format!("{err:#}"), true);
                }
            }
            return;
        }
        match remove_worktree(&self.main_repo_root, target_path, force) {
            Ok(()) => {
                if let Ok(fast) = list_worktrees_fast(&self.main_repo_root) {
                    self.worktrees = fast;
                }
                self.switch_to_worktree_idx(0, false);
                self.spawn_worktrees_refresh();
                self.save_workspace_state();
                self.set_toast("Removed worktree", false);
            }
            Err(err) => {
                self.set_toast(format!("{err:#}"), true);
            }
        }
    }

    fn handle_sidebar_key(&mut self, key: KeyEvent) {
        let rows = self.sidebar_rows();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if self.sidebar_filter_active {
            match key.code {
                KeyCode::Esc => {
                    if !self.sidebar_filter.is_empty() {
                        self.sidebar_filter.clear();
                        self.sidebar_cursor = 0;
                    }
                    self.sidebar_filter_active = false;
                }
                KeyCode::Backspace => {
                    self.sidebar_filter.pop();
                    self.sidebar_cursor = 0;
                }
                KeyCode::Down => {
                    self.sidebar_filter_active = false;
                    if let Some(idx) = rows
                        .iter()
                        .position(|r| matches!(r, SidebarRow::EnvItem { .. }))
                    {
                        self.sidebar_cursor = idx;
                    }
                }
                KeyCode::Enter => {
                    self.sidebar_filter_active = false;
                    let target = rows
                        .get(self.sidebar_cursor)
                        .copied()
                        .filter(|r| matches!(r, SidebarRow::EnvItem { .. }))
                        .or_else(|| {
                            rows.iter()
                                .copied()
                                .find(|r| matches!(r, SidebarRow::EnvItem { .. }))
                        });
                    if let Some(SidebarRow::EnvItem {
                        project_idx,
                        env_idx,
                    }) = target
                    {
                        self.switch_to_env(project_idx, env_idx, true);
                        if self.center_tab == CenterTab::Chat {
                            self.focus = FocusArea::Input;
                        }
                    }
                }
                KeyCode::Char(c) if !ctrl && !alt => {
                    self.sidebar_filter.push(c);
                    self.sidebar_cursor = 0;
                }
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char('/') | KeyCode::Char('f') if !ctrl && !alt => {
                self.sidebar_filter_active = true;
            }
            KeyCode::Esc if !self.sidebar_filter.is_empty() => {
                self.sidebar_filter.clear();
                self.sidebar_cursor = 0;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if self.sidebar_cursor + 1 < rows.len() {
                    self.sidebar_cursor += 1;
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.sidebar_cursor = self.sidebar_cursor.saturating_sub(1);
            }
            KeyCode::Enter => {
                if let Some(row) = rows.get(self.sidebar_cursor).copied() {
                    match row {
                        SidebarRow::ProjectHeader { project_idx } => {
                            if let Some(p) = self.manifest.projects.get_mut(project_idx) {
                                p.collapsed = !p.collapsed;
                                self.save_workspace_state();
                            }
                        }
                        SidebarRow::EnvItem {
                            project_idx,
                            env_idx,
                        } => {
                            self.switch_to_env(project_idx, env_idx, true);
                            if self.center_tab == CenterTab::Chat {
                                self.focus = FocusArea::Input;
                            }
                        }
                    }
                }
            }
            KeyCode::Char('+') | KeyCode::Char('n') => {
                let pi = rows
                    .get(self.sidebar_cursor)
                    .map(|r| match *r {
                        SidebarRow::ProjectHeader { project_idx } => project_idx,
                        SidebarRow::EnvItem { project_idx, .. } => project_idx,
                    })
                    .or_else(|| self.active_project_idx())
                    .unwrap_or(0);
                if let Some(p) = self.manifest.projects.get(pi) {
                    self.modal = Some(ModalState::NewEnvironment {
                        project_idx: pi,
                        project_name: p.name.clone(),
                        name: String::new(),
                        branch: String::new(),
                        is_worktree: true,
                        open_term: false,
                        field: 0,
                    });
                }
            }
            KeyCode::Char('P') => {
                self.open_project_picker();
            }
            KeyCode::Char('d') | KeyCode::Delete => {
                match rows.get(self.sidebar_cursor).copied() {
                    Some(SidebarRow::ProjectHeader { project_idx }) => {
                        self.prompt_remove_project(project_idx, false);
                    }
                    Some(SidebarRow::EnvItem {
                        project_idx,
                        env_idx,
                    }) => {
                        if let Some(env) = self.manifest.projects[project_idx]
                            .environments
                            .get(env_idx)
                            .cloned()
                        {
                            let dirty = env.kind == EnvKind::Worktree
                                && read_status_v2(&env.path).0.is_dirty();
                            if dirty {
                                self.modal = Some(ModalState::ConfirmDeleteWorktree {
                                    path: env.path,
                                    branch_label: env.name,
                                    is_dirty: true,
                                });
                            } else {
                                self.remove_environment(project_idx, env_idx, false);
                            }
                        }
                    }
                    None => {}
                }
            }
            KeyCode::Char('r') => {
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    self.sessions
                        .restart_session(&eid, &cwd, &self.config, None, None, None);
                    self.set_toast("Restarted session", false);
                }
            }
            KeyCode::Char('x') => {
                if let Some(eid) = self.active_env_id.clone() {
                    self.sessions.stop_session(&eid);
                    self.set_toast("Stopped session", false);
                }
            }
            KeyCode::Char('g') => {
                self.set_center_tab(CenterTab::Git);
            }
            KeyCode::Char('t') => {
                self.set_center_tab(CenterTab::Term);
            }
            KeyCode::Char('<') | KeyCode::Char(',') => {
                self.sidebar_width = self.sidebar_width.saturating_sub(3).clamp(18, 80);
                self.save_workspace_state();
            }
            KeyCode::Char('>') | KeyCode::Char('.') => {
                self.sidebar_width = (self.sidebar_width + 3).clamp(18, 80);
                self.save_workspace_state();
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.focus = FocusArea::Input;
            }
            _ => {}
        }
    }

    fn handle_chat_stream_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let wt_path = self.active_env_id.clone();
        match key.code {
            KeyCode::Char('i') | KeyCode::Enter => {
                self.focus = FocusArea::Input;
            }
            KeyCode::Char('/') => {
                self.focus = FocusArea::Input;
                self.input.set_text("/".to_string());
                self.slash_selected_idx = 0;
            }
            KeyCode::Char('h') | KeyCode::Left => {
                if self.show_sidebar {
                    self.focus = FocusArea::Sidebar;
                }
            }
            KeyCode::Char('l') | KeyCode::Right => {
                if self.show_inspector {
                    self.focus = FocusArea::Inspector;
                }
            }
            KeyCode::Char('d') if ctrl => {
                if let Some(p) = &wt_path
                    && let Some(st) = self.sessions.get_state_mut(p)
                {
                    st.scroll_down(12);
                }
            }
            KeyCode::Char('u') if ctrl => {
                if let Some(p) = &wt_path
                    && let Some(st) = self.sessions.get_state_mut(p)
                {
                    st.scroll_up(12);
                }
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if let Some(p) = &wt_path
                    && let Some(st) = self.sessions.get_state_mut(p)
                {
                    st.scroll_down(3);
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Some(p) = &wt_path
                    && let Some(st) = self.sessions.get_state_mut(p)
                {
                    st.scroll_up(3);
                }
            }
            KeyCode::PageDown => {
                if let Some(p) = &wt_path
                    && let Some(st) = self.sessions.get_state_mut(p)
                {
                    st.scroll_down(14);
                }
            }
            KeyCode::PageUp => {
                if let Some(p) = &wt_path
                    && let Some(st) = self.sessions.get_state_mut(p)
                {
                    st.scroll_up(14);
                }
            }
            KeyCode::Home => {
                if let Some(p) = &wt_path
                    && let Some(st) = self.sessions.get_state_mut(p)
                {
                    st.scroll_to_top();
                }
            }
            KeyCode::Char('G') | KeyCode::End => {
                if let Some(p) = &wt_path
                    && let Some(st) = self.sessions.get_state_mut(p)
                {
                    st.scroll_to_bottom();
                }
            }
            KeyCode::Char(' ') => {
                if let Some(p) = &wt_path
                    && let Some(st) = self.sessions.get_state_mut(p)
                {
                    st.toggle_collapse_last_or_selected();
                }
            }
            KeyCode::Char('o') => self.toggle_thoughts_and_details(),
            KeyCode::Char('y') => self.answer_permission(PermissionChoice::AllowOnce),
            KeyCode::Char('a') => self.answer_permission(PermissionChoice::AllowAlways),
            KeyCode::Char('n') => self.answer_permission(PermissionChoice::Deny),
            KeyCode::Char('g') => self.set_center_tab(CenterTab::Git),
            KeyCode::Char('t') => self.set_center_tab(CenterTab::Term),
            KeyCode::Char('e') => {
                if let Some(wt) = self.active_worktree().cloned()
                    && let Err(err) = launch_external_terminal_cmd(
                        &self.config.terminal_cmd,
                        &wt.path,
                        &wt.display_name(),
                    )
                {
                    self.set_toast(format!("{err:#}"), true);
                }
            }
            KeyCode::Char(c @ '1'..='5') => {
                let tab = match c {
                    '1' => InspectorTab::Agent,
                    '2' => InspectorTab::Skills,
                    '3' => InspectorTab::Mcp,
                    '4' => InspectorTab::HooksCredits,
                    _ => InspectorTab::Log,
                };
                self.open_inspector_tab(tab);
            }
            _ => {}
        }
    }

    fn spawn_branch_diff(&mut self, wt_path: PathBuf, base: String) {
        self.git_view.req_seq = self.git_view.req_seq.wrapping_add(1);
        let seq = self.git_view.req_seq;
        let tx = self.bg_tx.clone();
        tokio::task::spawn_blocking(move || {
            let title = format!("{base}...HEAD");
            let diff = load_branch_comparison_diff(&wt_path, &base);
            let _ = tx.send(BgEvent::GitDiffUpdated {
                req_seq: seq,
                title,
                diff,
            });
        });
    }

    fn request_selected_git_diff_async(&mut self) {
        let Some(wt) = self.active_worktree().cloned() else {
            return;
        };
        self.git_view.req_seq = self.git_view.req_seq.wrapping_add(1);
        let seq = self.git_view.req_seq;
        let tx = self.bg_tx.clone();

        match self.git_view.sub_tab {
            GitSubTab::Changes => {
                if let Some(file) = self
                    .git_view
                    .snapshot
                    .changed_files
                    .get(self.git_view.cursor)
                    .cloned()
                {
                    tokio::task::spawn_blocking(move || {
                        let title = file.path.clone();
                        let diff = load_working_file_diff(&wt.path, &file);
                        let _ = tx.send(BgEvent::GitDiffUpdated {
                            req_seq: seq,
                            title,
                            diff,
                        });
                    });
                } else {
                    self.git_view.diff_title = "working tree".to_string();
                    self.git_view.current_diff = "(working tree is clean)".to_string();
                }
            }
            GitSubTab::Branches => {
                if let Some(b) = self
                    .git_view
                    .snapshot
                    .branches
                    .get(self.git_view.cursor)
                    .cloned()
                {
                    tokio::task::spawn_blocking(move || {
                        let title = format!("{}...HEAD", b.name);
                        let diff = load_branch_comparison_diff(&wt.path, &b.name);
                        let _ = tx.send(BgEvent::GitDiffUpdated {
                            req_seq: seq,
                            title,
                            diff,
                        });
                    });
                }
            }
            GitSubTab::Commits => {
                if let Some(c) = self
                    .git_view
                    .snapshot
                    .commits
                    .get(self.git_view.cursor)
                    .cloned()
                {
                    tokio::task::spawn_blocking(move || {
                        let title = format!("{} {}", c.short_sha, c.subject);
                        let diff = load_commit_diff(&wt.path, &c.sha);
                        let _ = tx.send(BgEvent::GitDiffUpdated {
                            req_seq: seq,
                            title,
                            diff,
                        });
                    });
                } else {
                    self.git_view.current_diff = "(no commits yet)".to_string();
                }
            }
        }
    }

    fn handle_git_key(&mut self, key: KeyEvent) {
        let list_len = match self.git_view.sub_tab {
            GitSubTab::Changes => self.git_view.snapshot.changed_files.len(),
            GitSubTab::Branches => self.git_view.snapshot.branches.len(),
            GitSubTab::Commits => self.git_view.snapshot.commits.len(),
        };

        match key.code {
            KeyCode::Char('i') => {
                self.set_center_tab(CenterTab::Chat);
            }
            KeyCode::Char('t') => {
                self.set_center_tab(CenterTab::Term);
            }
            KeyCode::Char('1') | KeyCode::Char('c') => {
                self.git_view.sub_tab = GitSubTab::Changes;
                self.git_view.cursor = 0;
                self.request_selected_git_diff_async();
            }
            KeyCode::Char('2') | KeyCode::Char('b') => {
                self.git_view.sub_tab = GitSubTab::Branches;
                self.git_view.cursor = 0;
                self.request_selected_git_diff_async();
            }
            KeyCode::Char('3') | KeyCode::Char('l') => {
                self.git_view.sub_tab = GitSubTab::Commits;
                self.git_view.cursor = 0;
                self.request_selected_git_diff_async();
            }
            KeyCode::Left | KeyCode::Char('h') => {
                self.git_view.diff_focused = false;
            }
            KeyCode::Right if !self.git_view.diff_focused => {
                self.git_view.diff_focused = true;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if self.git_view.diff_focused {
                    self.git_view.diff_scroll =
                        (self.git_view.diff_scroll + 3).min(self.git_view.diff_max_scroll);
                } else if self.git_view.cursor + 1 < list_len {
                    self.git_view.cursor += 1;
                    self.request_selected_git_diff_async();
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if self.git_view.diff_focused {
                    self.git_view.diff_scroll = self.git_view.diff_scroll.saturating_sub(3);
                } else if self.git_view.cursor > 0 {
                    self.git_view.cursor -= 1;
                    self.request_selected_git_diff_async();
                }
            }
            KeyCode::Char('J') | KeyCode::PageDown => {
                self.git_view.diff_scroll =
                    (self.git_view.diff_scroll + 12).min(self.git_view.diff_max_scroll);
            }
            KeyCode::Char('K') | KeyCode::PageUp => {
                self.git_view.diff_scroll = self.git_view.diff_scroll.saturating_sub(12);
            }
            KeyCode::Char('r') => {
                self.spawn_worktrees_refresh();
                self.spawn_git_view_refresh();
                self.set_toast("Refreshing git status…", false);
            }
            KeyCode::Char('s') if self.git_view.sub_tab == GitSubTab::Changes => {
                if let Some(wt) = self.active_worktree().cloned()
                    && let Some(file) = self
                        .git_view
                        .snapshot
                        .changed_files
                        .get(self.git_view.cursor)
                        .cloned()
                {
                    match toggle_stage_file(&wt.path, &file) {
                        Ok(()) => {
                            self.spawn_worktrees_refresh();
                            self.spawn_git_view_refresh();
                        }
                        Err(e) => self.set_toast(format!("{e:#}"), true),
                    }
                }
            }
            KeyCode::Char('S') if self.git_view.sub_tab == GitSubTab::Changes => {
                if let Some(wt) = self.active_worktree().cloned() {
                    match stage_all(&wt.path) {
                        Ok(()) => {
                            self.spawn_worktrees_refresh();
                            self.spawn_git_view_refresh();
                            self.set_toast("Staged all changes", false);
                        }
                        Err(e) => self.set_toast(format!("{e:#}"), true),
                    }
                }
            }
            KeyCode::Char('B') => {
                if let Some(wt) = self.active_worktree().cloned() {
                    let base = self.git_view.snapshot.default_base.clone();
                    self.spawn_branch_diff(wt.path, base);
                }
            }
            KeyCode::Char('m') => {
                self.modal = Some(ModalState::CommitStaged {
                    message: String::new(),
                });
            }
            KeyCode::Enter if self.git_view.sub_tab == GitSubTab::Branches => {
                if let Some(b) = self
                    .git_view
                    .snapshot
                    .branches
                    .get(self.git_view.cursor)
                    .cloned()
                {
                    if let Some(wt_path) = &b.worktree_path
                        && let Some(idx) = self.worktrees.iter().position(|w| &w.path == wt_path)
                    {
                        self.switch_to_worktree_idx(idx, true);
                        self.set_toast(format!("Switched to worktree `{}`", b.name), false);
                    } else if let Some(wt) = self.active_worktree().cloned() {
                        match checkout_branch(&wt.path, &b.name) {
                            Ok(()) => {
                                self.spawn_worktrees_refresh();
                                self.spawn_git_view_refresh();
                                self.set_toast(format!("Checked out `{}`", b.name), false);
                            }
                            Err(e) => self.set_toast(format!("{e:#}"), true),
                        }
                    }
                }
            }
            KeyCode::Char('w') if self.git_view.sub_tab == GitSubTab::Branches => {
                if let Some(b) = self
                    .git_view
                    .snapshot
                    .branches
                    .get(self.git_view.cursor)
                    .cloned()
                {
                    let clean = b.name.strip_prefix("origin/").unwrap_or(&b.name).to_string();
                    self.create_or_switch_worktree(&clean, None, false, false);
                }
            }
            _ => {}
        }
    }

    fn handle_inspector_key(&mut self, key: KeyEvent) {
        let len = match self.inspector_tab {
            InspectorTab::Agent => self.agent_inspector_entries().len(),
            InspectorTab::Skills => self.skills_inspector_entries().len(),
            InspectorTab::Mcp => self.merged_mcp_rows().len(),
            InspectorTab::HooksCredits | InspectorTab::Log => 120,
        };

        match key.code {
            KeyCode::Char(c @ '1'..='5') => {
                self.inspector_tab = match c {
                    '1' => InspectorTab::Agent,
                    '2' => InspectorTab::Skills,
                    '3' => InspectorTab::Mcp,
                    '4' => InspectorTab::HooksCredits,
                    _ => InspectorTab::Log,
                };
                self.inspector_cursor = 0;
            }
            KeyCode::Left | KeyCode::Char('h') => {
                self.inspector_tab = match self.inspector_tab {
                    InspectorTab::Agent => InspectorTab::Log,
                    InspectorTab::Skills => InspectorTab::Agent,
                    InspectorTab::Mcp => InspectorTab::Skills,
                    InspectorTab::HooksCredits => InspectorTab::Mcp,
                    InspectorTab::Log => InspectorTab::HooksCredits,
                };
                self.inspector_cursor = 0;
            }
            KeyCode::Right | KeyCode::Char('l') => {
                self.inspector_tab = match self.inspector_tab {
                    InspectorTab::Agent => InspectorTab::Skills,
                    InspectorTab::Skills => InspectorTab::Mcp,
                    InspectorTab::Mcp => InspectorTab::HooksCredits,
                    InspectorTab::HooksCredits => InspectorTab::Log,
                    InspectorTab::Log => InspectorTab::Agent,
                };
                self.inspector_cursor = 0;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if self.inspector_cursor + 1 < len {
                    self.inspector_cursor += 1;
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.inspector_cursor = self.inspector_cursor.saturating_sub(1);
            }
            KeyCode::Enter | KeyCode::Char(' ') => self.activate_inspector_item(key.code),
            KeyCode::Char('<') | KeyCode::Char(',') => {
                self.inspector_width = self.inspector_width.saturating_sub(4).clamp(26, 84);
            }
            KeyCode::Char('>') | KeyCode::Char('.') => {
                self.inspector_width = (self.inspector_width + 4).clamp(26, 84);
            }
            KeyCode::Char('t') if self.inspector_tab == InspectorTab::Mcp => {
                let rows = self.merged_mcp_rows();
                if let Some(row) = rows.get(self.inspector_cursor) {
                    let name = row.name.clone();
                    self.open_mcp_tools_browser(Some(&name));
                }
            }
            KeyCode::Char('p') if self.inspector_tab == InspectorTab::Mcp => {
                let rows = self.merged_mcp_rows();
                if let Some(row) = rows.get(self.inspector_cursor) {
                    let name = row.name.clone();
                    self.spawn_kiro_cli_subcommand(
                        format!("kiro-cli mcp status --name {name}"),
                        vec!["mcp".into(), "status".into(), "--name".into(), name],
                        false,
                    );
                }
            }
            KeyCode::Char('v') if self.inspector_tab == InspectorTab::Agent => {
                let entries = self.agent_inspector_entries();
                if let Some(entry) = entries.get(self.inspector_cursor)
                    && let AgentEntryAction::SwitchAndViewFile { path, agent_name } = &entry.action
                    && let Ok(content) = fs::read_to_string(path)
                {
                    self.modal = Some(ModalState::FileViewer {
                        title: format!("Agent: {agent_name} ({})", path.display()),
                        content,
                        scroll: 0,
                    });
                }
            }
            KeyCode::Char('v') if self.inspector_tab == InspectorTab::Mcp => {
                let rows = self.merged_mcp_rows();
                if let Some(row) = rows.get(self.inspector_cursor) {
                    let name = row.name.clone();
                    self.open_mcp_tools_browser(Some(&name));
                }
            }
            KeyCode::Char('R') => {
                if let Some((eid, cwd)) = self.active_env_ctx() {
                    self.sessions.restart_session(&eid, &cwd, &self.config, None, None, None);
                    self.set_toast("Restarted session to apply config", false);
                }
            }
            _ => {}
        }
    }

    fn activate_inspector_item(&mut self, code: KeyCode) {
        match self.inspector_tab {
            InspectorTab::Agent => {
                let entries = self.agent_inspector_entries();
                let Some(entry) = entries.get(self.inspector_cursor) else {
                    return;
                };
                match &entry.action {
                    AgentEntryAction::SwitchMode(mode_id) => {
                        if let Some((eid, cwd)) = self.active_env_ctx() {
                            self.sessions.switch_agent(&eid, &cwd, &self.config, mode_id.clone());
                        }
                    }
                    AgentEntryAction::PickConfigOption {
                        config_id,
                        title,
                        choices,
                    } => {
                        let cursor = choices.iter().position(|c| c.is_current).unwrap_or(0);
                        self.modal = Some(ModalState::SearchablePicker {
                            title: title.clone(),
                            config_id: Some(config_id.clone()),
                            query: String::new(),
                            choices: choices.clone(),
                            cursor,
                        });
                    }
                    AgentEntryAction::SwitchAndViewFile { agent_name, .. } => {
                        if let Some((eid, cwd)) = self.active_env_ctx() {
                            self.sessions.switch_agent(&eid, &cwd, &self.config, agent_name.clone());
                        }
                    }
                }
            }
            InspectorTab::Skills => {
                let entries = self.skills_inspector_entries();
                if let Some(e) = entries.get(self.inspector_cursor)
                    && let Some(path) = &e.path
                {
                    match fs::read_to_string(path) {
                        Ok(content) => {
                            self.modal = Some(ModalState::FileViewer {
                                title: format!("{} ({})", e.title, path.display()),
                                content,
                                scroll: 0,
                            });
                        }
                        Err(err) => self.set_toast(format!("Cannot read file: {err}"), true),
                    }
                }
            }
            InspectorTab::Mcp => {
                let rows = self.merged_mcp_rows();
                if let Some(row) = rows.get(self.inspector_cursor) {
                    let name = row.name.clone();
                    if code == KeyCode::Char(' ') {
                        self.toggle_mcp_by_name(&name);
                    } else {
                        // Enter / mouse click opens interactive MCP Tools Explorer!
                        self.open_mcp_tools_browser(Some(&name));
                    }
                }
            }
            InspectorTab::HooksCredits | InspectorTab::Log => {}
        }
    }

    fn toggle_mcp_by_name(&mut self, server_name: &str) {
        let Some(cfg_srv) = self
            .catalog
            .mcp_servers
            .iter()
            .find(|s| s.name == server_name)
            .cloned()
        else {
            self.set_toast(
                format!("Server `{server_name}` is not defined in a writable mcp.json"),
                true,
            );
            return;
        };

        match toggle_mcp_server_disabled(&cfg_srv.source_path, &cfg_srv.name) {
            Ok(now_disabled) => {
                if let Some(wt) = self.active_worktree().cloned() {
                    self.spawn_catalog_refresh(&wt.path);
                    if let Some(eid) = self.active_env_id.clone() && let Some(st) = self.sessions.get_state_mut(&eid) {
                        st.mcp_restart_needed = true;
                    }
                }
                let verb = if now_disabled { "Disabled" } else { "Enabled" };
                self.set_toast(
                    format!("{verb} MCP `{server_name}` — press Ctrl+R to reload session"),
                    false,
                );
            }
            Err(err) => self.set_toast(format!("{err:#}"), true),
        }
    }

    fn handle_modal_key(&mut self, key: KeyEvent) {
        let Some(mut modal) = self.modal.take() else {
            return;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

        match &mut modal {
            ModalState::ProjectPicker { query, cursor } => {
                let items = self.filtered_project_picker_items(query);
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Char('o') if ctrl => {
                        self.spawn_folder_picker_dialog();
                        return;
                    }
                    KeyCode::Char('d') if ctrl => {
                        let sel = (*cursor).min(items.len().saturating_sub(1));
                        if let Some(ProjectPickerItem::Saved { project_idx, .. }) = items.get(sel) {
                            let pi = *project_idx;
                            self.prompt_remove_project(pi, true);
                            if self.modal.is_some() {
                                return;
                            }
                        }
                    }
                    KeyCode::Delete if query.is_empty() => {
                        let sel = (*cursor).min(items.len().saturating_sub(1));
                        if let Some(ProjectPickerItem::Saved { project_idx, .. }) = items.get(sel) {
                            let pi = *project_idx;
                            self.prompt_remove_project(pi, true);
                            if self.modal.is_some() {
                                return;
                            }
                        }
                    }
                    KeyCode::Up => {
                        *cursor = cursor.saturating_sub(1);
                    }
                    KeyCode::Down => {
                        if *cursor + 1 < items.len() {
                            *cursor += 1;
                        }
                    }
                    KeyCode::Backspace => {
                        query.pop();
                        *cursor = 0;
                    }
                    KeyCode::Tab => {
                        if let Some(ProjectPickerItem::BrowseDir { path, .. }) =
                            items.get(*cursor)
                        {
                            *query = format!("{}/", shorten_home_path(path));
                            *cursor = 0;
                        }
                    }
                    KeyCode::Enter => {
                        let sel = (*cursor).min(items.len().saturating_sub(1));
                        if let Some(item) = items.get(sel).cloned() {
                            match item {
                                ProjectPickerItem::BrowseDir { path, is_git: false, .. } => {
                                    *query = format!("{}/", shorten_home_path(&path));
                                    *cursor = 0;
                                }
                                other => {
                                    self.modal = Some(modal);
                                    if self.activate_project_picker_item(other) {
                                        self.modal = None;
                                    }
                                    return;
                                }
                            }
                        } else if !query.trim().is_empty() {
                            let p = query.trim().to_string();
                            self.add_project_path(&p, None);
                            return;
                        }
                    }
                    KeyCode::Char(c) if !ctrl => {
                        query.push(c);
                        *cursor = 0;
                    }
                    _ => {}
                }
            }
            ModalState::NewEnvironment {
                project_idx,
                name,
                branch,
                is_worktree,
                open_term,
                field,
                ..
            } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Tab => *field = (*field + 1) % 3,
                KeyCode::BackTab => *field = (*field + 2) % 3,
                KeyCode::Char('t') if ctrl => *open_term = !*open_term,
                KeyCode::Char(' ') if *field == 2 => *is_worktree = !*is_worktree,
                KeyCode::Left | KeyCode::Right if *field == 2 => *is_worktree = !*is_worktree,
                KeyCode::Backspace => match *field {
                    0 => {
                        name.pop();
                    }
                    1 => {
                        branch.pop();
                    }
                    _ => {}
                },
                KeyCode::Enter => {
                    let pi = *project_idx;
                    let n = name.trim().to_string();
                    let b = (!branch.trim().is_empty()).then(|| branch.trim().to_string());
                    let is_wt = *is_worktree;
                    let want_term = *open_term;
                    if !n.is_empty() {
                        self.create_environment(pi, &n, b.as_deref(), is_wt, want_term);
                    }
                    return;
                }
                KeyCode::Char(c) if !ctrl => match *field {
                    0 => name.push(c),
                    1 => branch.push(c),
                    _ => {}
                },
                _ => {}
            },
            ModalState::RenameItem { target, value, .. } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Backspace => {
                    value.pop();
                }
                KeyCode::Enter => {
                    let new_val = value.trim().to_string();
                    if !new_val.is_empty() {
                        match target.clone() {
                            RenameTarget::Project(pi) => {
                                if let Some(p) = self.manifest.projects.get_mut(pi) {
                                    p.name = new_val;
                                }
                            }
                            RenameTarget::Environment(pi, ei) => {
                                if let Some(e) = self.manifest.projects.get_mut(pi).and_then(|p| p.environments.get_mut(ei)) {
                                    e.name = new_val;
                                }
                            }
                            RenameTarget::ChatTab { env_id, chat_id } => {
                                self.sessions.rename_chat_tab(&env_id, chat_id, new_val);
                            }
                            RenameTarget::TermTab { env_id, term_id } => {
                                self.ptys.rename_tab(&env_id, term_id, new_val);
                            }
                        }
                        self.save_workspace_state();
                    }
                    return;
                }
                KeyCode::Char(c) if !ctrl => value.push(c),
                _ => {}
            },
            ModalState::WorktreePalette {
                query,
                cursor,
                open_term,
            } => {
                let items = self.filtered_worktree_palette_items(query);
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Up => *cursor = cursor.saturating_sub(1),
                    KeyCode::Down => {
                        if *cursor + 1 < items.len() {
                            *cursor += 1;
                        }
                    }
                    KeyCode::Char('t') if ctrl => *open_term = !*open_term,
                    KeyCode::Char('d') if ctrl => {
                        if let Some((false, branch, _)) = items.get(*cursor).cloned() {
                            self.execute_local_command(LocalCommand::WorktreeRemove {
                                target: Some(branch),
                                force: false,
                            });
                            return;
                        }
                    }
                    KeyCode::Backspace => {
                        query.pop();
                        *cursor = 0;
                    }
                    KeyCode::Enter => {
                        let want_term = *open_term;
                        if let Some((is_create, name, _)) = items.get(*cursor).cloned() {
                            if is_create {
                                self.create_or_switch_worktree(&name, None, want_term, false);
                            } else {
                                self.create_or_switch_worktree(&name, None, want_term, false);
                            }
                        } else if !query.trim().is_empty() {
                            let q = query.trim().to_string();
                            self.create_or_switch_worktree(&q, None, want_term, false);
                        }
                        return;
                    }
                    KeyCode::Char(c) if !ctrl => {
                        query.push(c);
                        *cursor = 0;
                    }
                    _ => {}
                }
            }
            ModalState::ConfirmDeleteWorktree {
                path,
                branch_label: _,
                is_dirty,
            } => match key.code {
                KeyCode::Esc | KeyCode::Char('n') => return,
                KeyCode::Char('F') => {
                    let target = path.clone();
                    self.perform_delete_worktree(&target, true);
                    return;
                }
                KeyCode::Char('y') | KeyCode::Enter if !*is_dirty => {
                    let target = path.clone();
                    self.perform_delete_worktree(&target, false);
                    return;
                }
                _ => {}
            },
            ModalState::ConfirmRemoveProject {
                project_idx,
                return_to_picker,
                ..
            } => match key.code {
                KeyCode::Esc | KeyCode::Char('n') => {
                    if *return_to_picker {
                        self.open_project_picker();
                    }
                    return;
                }
                KeyCode::Char('y') | KeyCode::Enter => {
                    let pi = *project_idx;
                    let back = *return_to_picker;
                    self.remove_project(pi);
                    if back {
                        self.open_project_picker();
                    }
                    return;
                }
                _ => {}
            },
            ModalState::CommitStaged { message } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Backspace => {
                    message.pop();
                }
                KeyCode::Enter => {
                    let msg = message.clone();
                    if let Some(wt) = self.active_worktree().cloned() {
                        match commit_staged(&wt.path, &msg) {
                            Ok(summary) => {
                                self.spawn_worktrees_refresh();
                                self.spawn_git_view_refresh();
                                self.set_toast(summary, false);
                            }
                            Err(e) => self.set_toast(format!("{e:#}"), true),
                        }
                    }
                    return;
                }
                KeyCode::Char(c) if !ctrl => message.push(c),
                _ => {}
            },
            ModalState::SearchablePicker {
                title: _,
                config_id,
                query,
                choices,
                cursor,
            } => {
                let filtered_len = filter_picker_choices(choices, query).len();
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Up => *cursor = cursor.saturating_sub(1),
                    KeyCode::Down => {
                        if *cursor + 1 < filtered_len {
                            *cursor += 1;
                        }
                    }
                    KeyCode::Backspace => {
                        query.pop();
                        *cursor = 0;
                    }
                    KeyCode::Enter => {
                        let filtered = filter_picker_choices(choices, query);
                        let selected = filtered
                            .get(*cursor)
                            .or_else(|| filtered.first())
                            .map(|c| c.value.clone());
                        if let Some(val) = selected
                            && let Some((eid, cwd)) = self.active_env_ctx()
                        {
                            if let Some(cid) = config_id.clone() {
                                self.sessions.set_config_option(&eid, &cwd, &self.config, cid, val);
                            } else {
                                self.sessions.switch_agent(&eid, &cwd, &self.config, val);
                            }
                        }
                        return;
                    }
                    KeyCode::Char(c) if !ctrl => {
                        query.push(c);
                        *cursor = 0;
                    }
                    _ => {}
                }
            }
            ModalState::ResumePicker { sessions, cursor } => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => return,
                KeyCode::Char('j') | KeyCode::Down => {
                    if *cursor + 1 < sessions.len() {
                        *cursor += 1;
                    }
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    *cursor = cursor.saturating_sub(1);
                }
                KeyCode::Char('f') => {
                    if let Some((eid, cwd)) = self.active_env_ctx() {
                        self.sessions.fork_current_session(&eid, &cwd, &self.config);
                        self.set_toast("Forked current Kiro session", false);
                    }
                    return;
                }
                KeyCode::Char('n') => {
                    if let Some((eid, cwd)) = self.active_env_ctx() {
                        self.sessions.start_fresh_session(&eid, &cwd, &self.config);
                        self.set_toast("Started new Kiro session", false);
                    }
                    return;
                }
                KeyCode::Char('d') => {
                    if let Some(s) = sessions.get(*cursor).cloned()
                        && let Some(eid) = self.active_env_id.clone()
                    {
                        self.sessions.delete_saved_session(&eid, s.session_id.clone());
                        sessions.remove(*cursor);
                        if *cursor > 0 && *cursor >= sessions.len() {
                            *cursor = sessions.len().saturating_sub(1);
                        }
                        self.set_toast(format!("Deleted session `{}`", s.title), false);
                    }
                }
                KeyCode::Enter => {
                    if let Some(s) = sessions.get(*cursor).cloned()
                        && let Some((eid, cwd)) = self.active_env_ctx()
                    {
                        self.sessions.resume_session(&eid, &cwd, &self.config, s.session_id);
                    }
                    return;
                }
                _ => {}
            },
            ModalState::McpToolsBrowser {
                server_name,
                query,
                filter,
                cursor,
            } => {
                let s_name = server_name.clone();
                let q = query.clone();
                let flt = *filter;
                let filtered = self.filtered_mcp_tools(&s_name, &q, flt);
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Tab => {
                        *filter = filter.next();
                        *cursor = 0;
                    }
                    KeyCode::BackTab => {
                        *filter = filter.next().next();
                        *cursor = 0;
                    }
                    KeyCode::Up => *cursor = cursor.saturating_sub(1),
                    KeyCode::Down => {
                        if *cursor + 1 < filtered.len() {
                            *cursor += 1;
                        }
                    }
                    KeyCode::Backspace => {
                        query.pop();
                        *cursor = 0;
                    }
                    KeyCode::Char('s') if ctrl => {
                        self.toggle_mcp_by_name(&s_name);
                    }
                    KeyCode::Char('p') if ctrl => {
                        self.spawn_kiro_cli_subcommand(
                            format!("kiro-cli mcp status --name {s_name}"),
                            vec!["mcp".into(), "status".into(), "--name".into(), s_name],
                            false,
                        );
                        return;
                    }
                    KeyCode::Char('r') if ctrl => {
                        if let Some((eid, cwd)) = self.active_env_ctx() {
                            self.sessions.restart_session(&eid, &cwd, &self.config, None, None, None);
                            self.set_toast("Restarted session to apply MCP tools", false);
                        }
                        return;
                    }
                    KeyCode::Char('a') if ctrl => {
                        if let Some(tool) = filtered.get(*cursor) {
                            self.toggle_mcp_tool_field(&s_name, &tool.name, true);
                        }
                    }
                    KeyCode::Enter => {
                        if let Some(tool) = filtered.get(*cursor) {
                            self.toggle_mcp_tool_field(&s_name, &tool.name, false);
                        }
                    }
                    KeyCode::Char(' ') if query.is_empty() => {
                        if let Some(tool) = filtered.get(*cursor) {
                            self.toggle_mcp_tool_field(&s_name, &tool.name, false);
                        }
                    }
                    KeyCode::Char(c) if !ctrl => {
                        query.push(c);
                        *cursor = 0;
                    }
                    _ => {}
                }
            }
            ModalState::FileViewer { scroll, .. } | ModalState::Help { scroll } => {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => return,
                    KeyCode::Char('j') | KeyCode::Down => *scroll = scroll.saturating_add(2),
                    KeyCode::Char('k') | KeyCode::Up => *scroll = scroll.saturating_sub(2),
                    KeyCode::PageDown => *scroll = scroll.saturating_add(12),
                    KeyCode::PageUp => *scroll = scroll.saturating_sub(12),
                    _ => {}
                }
            }
        }

        self.modal = Some(modal);
    }

    fn answer_permission(&mut self, choice: PermissionChoice) {
        if let Some(eid) = self.active_env_id.clone() {
            self.sessions.answer_front_permission(&eid, choice);
            self.perm_cursor = 0;
        }
    }

    fn find_config_id_for(&self, needle: &str) -> Option<String> {
        let eid = self.active_env_id.as_deref()?;
        let st = self.sessions.get_state(eid)?;
        st.config_options
            .iter()
            .find(|o| {
                o.id.to_lowercase().contains(needle) || o.category.to_lowercase().contains(needle)
            })
            .map(|o| o.id.clone())
    }

    pub fn agent_inspector_entries(&self) -> Vec<AgentInspectorEntry> {
        let mut out = Vec::new();
        let st = self.active_env_id.as_deref().and_then(|eid| self.sessions.get_state(eid));
        let active_agent = st.map(|s| s.current_agent.as_str()).unwrap_or("");

        if let Some(s) = st {
            for opt in &s.config_options {
                if opt.id == "mode" || opt.category == "mode" {
                    continue;
                }
                let choices: Vec<PickerChoice> = opt
                    .options
                    .iter()
                    .map(|c| {
                        let mut badge_parts = Vec::new();
                        if let Some(mult) = c.rate_multiplier {
                            badge_parts.push(format!("{mult}x cr"));
                        }
                        if !c.effort_levels.is_empty() {
                            badge_parts.push(format!("effort: {}", c.effort_levels.join("/")));
                        }
                        PickerChoice {
                            value: c.value.clone(),
                            name: c.name.clone(),
                            badge: badge_parts.join(" · "),
                            description: c.description.clone(),
                            is_current: c.value == opt.current_value,
                        }
                    })
                    .collect();
                if !choices.is_empty() {
                    out.push(AgentInspectorEntry {
                        label: format!("{}: {}", opt.name, opt.current_value),
                        badge: "config".to_string(),
                        detail: "Press Enter to select option".to_string(),
                        is_active: true,
                        action: AgentEntryAction::PickConfigOption {
                            config_id: opt.id.clone(),
                            title: format!("Select {}", opt.name),
                            choices,
                        },
                    });
                }
            }

            for m in &s.modes {
                out.push(AgentInspectorEntry {
                    label: m.name.clone(),
                    badge: m.source.clone(),
                    detail: if m.description.is_empty() {
                        m.id.clone()
                    } else {
                        m.description.clone()
                    },
                    is_active: m.id == active_agent,
                    action: AgentEntryAction::SwitchMode(m.id.clone()),
                });
            }
        }

        for af in &self.catalog.agents {
            if out.iter().any(|e| e.label == af.name) {
                continue;
            }
            let model_note = af
                .model
                .as_deref()
                .map(|m| format!("model: {m} · "))
                .unwrap_or_default();
            let detail = if !af.description.is_empty() {
                format!("{model_note}{}", af.description)
            } else {
                format!(
                    "{model_note}{} tools · {} mcp",
                    af.tools.len(),
                    af.mcp_servers.len()
                )
            };
            out.push(AgentInspectorEntry {
                label: af.name.clone(),
                badge: format!("{} file", af.scope.label()),
                detail,
                is_active: af.name == active_agent,
                action: AgentEntryAction::SwitchAndViewFile {
                    agent_name: af.name.clone(),
                    path: af.path.clone(),
                },
            });
        }
        out
    }

    pub fn skills_inspector_entries(&self) -> Vec<SkillInspectorEntry> {
        let mut out = Vec::new();
        let st = self.active_env_id.as_deref().and_then(|eid| self.sessions.get_state(eid));

        if let Some(s) = st {
            for rs in &s.runtime_skills {
                let fs_path = rs
                    .uri
                    .strip_prefix("file://")
                    .map(PathBuf::from)
                    .or_else(|| {
                        self.catalog
                            .skills
                            .iter()
                            .find(|c| c.name == rs.name)
                            .map(|c| c.path.clone())
                    });
                let tok_note = if rs.tokens > 0 {
                    format!(" · {} tok", rs.tokens)
                } else {
                    String::new()
                };
                out.push(SkillInspectorEntry {
                    title: rs.name.clone(),
                    badge: format!("skill · {}{tok_note}", rs.scope),
                    subtitle: rs.description.clone(),
                    matched: rs.matched,
                    is_runtime: true,
                    path: fs_path,
                });
            }
            for doc in &s.runtime_steering {
                let fs_path = doc
                    .uri
                    .strip_prefix("file://")
                    .map(PathBuf::from)
                    .or_else(|| {
                        self.catalog
                            .steering
                            .iter()
                            .find(|c| c.name == doc.name)
                            .map(|c| c.path.clone())
                    });
                out.push(SkillInspectorEntry {
                    title: doc.name.clone(),
                    badge: format!("steering · {} · {}", doc.inclusion, doc.scope),
                    subtitle: doc.uri.clone(),
                    matched: doc.inclusion == "always",
                    is_runtime: true,
                    path: fs_path,
                });
            }
        }

        for sk in &self.catalog.skills {
            if out.iter().any(|e| e.title == sk.name) {
                continue;
            }
            out.push(SkillInspectorEntry {
                title: sk.name.clone(),
                badge: format!("skill · {}", sk.scope.label()),
                subtitle: sk.description.clone(),
                matched: false,
                is_runtime: false,
                path: Some(sk.path.clone()),
            });
        }

        for st_file in &self.catalog.steering {
            if out.iter().any(|e| e.title == st_file.name) {
                continue;
            }
            let sub = st_file
                .file_match
                .clone()
                .unwrap_or_else(|| st_file.path.to_string_lossy().to_string());
            out.push(SkillInspectorEntry {
                title: st_file.name.clone(),
                badge: format!("steering · {} · {}", st_file.inclusion, st_file.scope.label()),
                subtitle: sub,
                matched: false,
                is_runtime: false,
                path: Some(st_file.path.clone()),
            });
        }

        out
    }

    pub fn merged_mcp_rows(&self) -> Vec<MergedMcpRow> {
        let mut rows: Vec<MergedMcpRow> = Vec::new();
        let st = self.active_env_id.as_deref().and_then(|eid| self.sessions.get_state(eid));

        for cfg in &self.catalog.mcp_servers {
            let rt = st.and_then(|s| s.mcp_runtime.iter().find(|r| r.name == cfg.name));
            let used = st
                .and_then(|s| s.mcp_call_counts.get(&cfg.name).copied())
                .unwrap_or(0);
            let status = if cfg.disabled {
                "disabled".to_string()
            } else if let Some(r) = rt {
                r.status.clone()
            } else {
                "configured".to_string()
            };
            let tools = self.mcp_tools_for_server(&cfg.name);
            let enabled_tools = tools.iter().filter(|t| !t.effective_disabled).count();
            let disabled_tools = tools.len().saturating_sub(enabled_tools);
            rows.push(MergedMcpRow {
                name: cfg.name.clone(),
                scope: cfg.scope.label().to_string(),
                status,
                disabled: cfg.disabled,
                tool_count: tools.len(),
                enabled_tools,
                disabled_tools,
                transport: cfg.transport_summary.clone(),
                error: rt.and_then(|r| r.error.clone()),
                used_count: used,
                source_path: Some(cfg.source_path.clone()),
            });
        }

        if let Some(s) = st {
            for rt in &s.mcp_runtime {
                if rows.iter().any(|r| r.name == rt.name) {
                    continue;
                }
                let used = s.mcp_call_counts.get(&rt.name).copied().unwrap_or(0);
                let tools = self.mcp_tools_for_server(&rt.name);
                let enabled_tools = tools.iter().filter(|t| !t.effective_disabled).count();
                let disabled_tools = tools.len().saturating_sub(enabled_tools);
                rows.push(MergedMcpRow {
                    name: rt.name.clone(),
                    scope: rt.scope.clone(),
                    status: rt.status.clone(),
                    disabled: rt.status == "disabled",
                    tool_count: tools.len(),
                    enabled_tools,
                    disabled_tools,
                    transport: "acp runtime".to_string(),
                    error: rt.error.clone(),
                    used_count: used,
                    source_path: None,
                });
            }
        }
        rows
    }

    /// Merges live ACP MCP tools, `_kiro/tools/didChange` tags, and `mcp.json` `disabledTools` / `autoApprove`
    /// so every single available tool (both enabled AND disabled) is visible!
    pub fn mcp_tools_for_server(&self, server_name: &str) -> Vec<McpToolRow> {
        let st = self.active_env_id.as_deref().and_then(|eid| self.sessions.get_state(eid));
        let cfg = self
            .catalog
            .mcp_servers
            .iter()
            .find(|c| c.name == server_name);

        let server_disabled = cfg.map(|c| c.disabled).unwrap_or(false)
            || st
                .and_then(|s| s.mcp_runtime.iter().find(|r| r.name == server_name))
                .map(|r| r.status == "disabled")
                .unwrap_or(false);

        let mut rows: Vec<McpToolRow> = Vec::new();

        // 1. Live tools from `_kiro/mcp/status`
        if let Some(s) = st
            && let Some(rt) = s.mcp_runtime.iter().find(|r| r.name == server_name)
        {
            for t in &rt.tools {
                let in_dis = cfg
                    .map(|c| c.disabled_tools.iter().any(|d| d == &t.name))
                    .unwrap_or(false);
                let auto_app = cfg
                    .map(|c| {
                        c.auto_approve
                            .iter()
                            .any(|a| a == &t.name || a == "*")
                    })
                    .unwrap_or(false);
                let used = s
                    .tool_call_counts
                    .get(&format!("mcp:{server_name}/{}", t.name))
                    .copied()
                    .unwrap_or(0);
                let eff_dis = server_disabled || in_dis || t.disabled;
                rows.push(McpToolRow {
                    name: t.name.clone(),
                    description: t.description.clone(),
                    params: t.params.clone(),
                    server_disabled,
                    in_disabled_tools: in_dis,
                    runtime_disabled: t.disabled,
                    effective_disabled: eff_dis,
                    auto_approved: auto_app,
                    used_count: used,
                });
            }
        }

        // 2. Active `@server/tool` tags from `_kiro/tools/didChange` (if not already present)
        if let Some(s) = st {
            let prefix = format!("@{server_name}/");
            for tag in &s.tool_tags {
                if let Some(tool_name) = tag.tag.strip_prefix(&prefix)
                    && !rows.iter().any(|r| r.name == tool_name)
                {
                    let in_dis = cfg
                        .map(|c| c.disabled_tools.iter().any(|d| d == tool_name))
                        .unwrap_or(false);
                    let auto_app = cfg
                        .map(|c| c.auto_approve.iter().any(|a| a == tool_name || a == "*"))
                        .unwrap_or(false);
                    let used = s
                        .tool_call_counts
                        .get(&format!("mcp:{server_name}/{tool_name}"))
                        .copied()
                        .unwrap_or(0);
                    rows.push(McpToolRow {
                        name: tool_name.to_string(),
                        description: tag.description.clone(),
                        params: Vec::new(),
                        server_disabled,
                        in_disabled_tools: in_dis,
                        runtime_disabled: false,
                        effective_disabled: server_disabled || in_dis,
                        auto_approved: auto_app,
                        used_count: used,
                    });
                }
            }
        }

        // 3. Tools explicitly listed in `mcp.json` `disabledTools` or `autoApprove`
        if let Some(c) = cfg {
            for dt in &c.disabled_tools {
                if !rows.iter().any(|r| &r.name == dt) {
                    let auto_app = c.auto_approve.iter().any(|a| a == dt || a == "*");
                    rows.push(McpToolRow {
                        name: dt.clone(),
                        description: "Excluded via `disabledTools` in mcp.json".to_string(),
                        params: Vec::new(),
                        server_disabled,
                        in_disabled_tools: true,
                        runtime_disabled: true,
                        effective_disabled: true,
                        auto_approved: auto_app,
                        used_count: 0,
                    });
                }
            }
            for at in &c.auto_approve {
                if at != "*" && !rows.iter().any(|r| &r.name == at) {
                    rows.push(McpToolRow {
                        name: at.clone(),
                        description: "Listed in `autoApprove` in mcp.json".to_string(),
                        params: Vec::new(),
                        server_disabled,
                        in_disabled_tools: false,
                        runtime_disabled: false,
                        effective_disabled: server_disabled,
                        auto_approved: true,
                        used_count: 0,
                    });
                }
            }
        }

        rows
    }

    pub fn filtered_mcp_tools(
        &self,
        server_name: &str,
        query: &str,
        filter: McpToolFilter,
    ) -> Vec<McpToolRow> {
        let q = query.trim().to_lowercase();
        self.mcp_tools_for_server(server_name)
            .into_iter()
            .filter(|t| match filter {
                McpToolFilter::All => true,
                McpToolFilter::EnabledOnly => !t.effective_disabled,
                McpToolFilter::DisabledOnly => t.effective_disabled,
            })
            .filter(|t| {
                q.is_empty()
                    || t.name.to_lowercase().contains(&q)
                    || t.description.to_lowercase().contains(&q)
            })
            .collect()
    }

    pub fn open_mcp_tools_browser(&mut self, server_opt: Option<&str>) {
        let rows = self.merged_mcp_rows();
        if rows.is_empty() {
            self.open_inspector_tab(InspectorTab::Mcp);
            self.set_toast("No MCP servers configured yet", true);
            return;
        }
        let target_name = if let Some(q) = server_opt {
            let ql = q.to_lowercase();
            rows.iter()
                .find(|r| r.name.to_lowercase() == ql || r.name.to_lowercase().contains(&ql))
                .map(|r| r.name.clone())
        } else {
            rows.get(self.inspector_cursor.min(rows.len() - 1))
                .or_else(|| rows.first())
                .map(|r| r.name.clone())
        };

        if let Some(server_name) = target_name {
            self.modal = Some(ModalState::McpToolsBrowser {
                server_name,
                query: String::new(),
                filter: McpToolFilter::All,
                cursor: 0,
            });
        } else {
            self.open_inspector_tab(InspectorTab::Mcp);
        }
    }

    fn toggle_mcp_tool_field(&mut self, server_name: &str, tool_name: &str, is_auto_approve: bool) {
        let Some(cfg_srv) = self
            .catalog
            .mcp_servers
            .iter()
            .find(|s| s.name == server_name)
            .cloned()
        else {
            self.set_toast(
                format!("Server `{server_name}` has no writable mcp.json entry"),
                true,
            );
            return;
        };

        let res = if is_auto_approve {
            toggle_mcp_tool_auto_approve(&cfg_srv.source_path, &cfg_srv.name, tool_name)
        } else {
            toggle_mcp_tool_disabled(&cfg_srv.source_path, &cfg_srv.name, tool_name)
        };

        match res {
            Ok(now_set) => {
                // Immediately update in-memory catalog too so modal badge flips without waiting!
                if let Some(wt) = self.active_worktree().cloned() {
                    self.catalog = KiroCatalog::scan(&wt.path);
                    if let Some(eid) = self.active_env_id.clone() && let Some(st) = self.sessions.get_state_mut(&eid) {
                        st.mcp_restart_needed = true;
                    }
                }
                let msg = if is_auto_approve {
                    if now_set {
                        format!("Added `{tool_name}` to autoApprove — Ctrl+R to reload")
                    } else {
                        format!("Removed `{tool_name}` from autoApprove — Ctrl+R to reload")
                    }
                } else if now_set {
                    format!("Disabled tool `{tool_name}` in mcp.json — Ctrl+R to reload")
                } else {
                    format!("Enabled tool `{tool_name}` in mcp.json — Ctrl+R to reload")
                };
                self.set_toast(msg, false);
            }
            Err(err) => self.set_toast(format!("{err:#}"), true),
        }
    }

    fn export_active_transcript(&mut self, custom_path: Option<&str>) {
        let Some((eid, cwd)) = self.active_env_ctx() else {
            return;
        };
        let label = self
            .active_env()
            .map(|e| format!("{} ({})", e.name, e.branch))
            .unwrap_or_else(|| "session".to_string());
        let Some(st) = self.sessions.get_state(&eid) else {
            return;
        };

        let mut md = format!(
            "# Kiro Session Export — {}\n\n- Directory: `{}`\n- Agent: `{}`\n- Model: `{}`\n- Credits: `{:.3}`\n\n---\n\n",
            label,
            cwd.display(),
            st.current_agent,
            st.current_model,
            st.session_credits
        );
        for item in &st.messages {
            match item {
                ChatItem::User { text, ts } => {
                    md.push_str(&format!("## User ({})\n\n{}\n\n", ts.format("%H:%M:%S"), text));
                }
                ChatItem::Thought { text, .. } => {
                    md.push_str(&format!("> **Thought:**\n> {}\n\n", text.replace('\n', "\n> ")));
                }
                ChatItem::ToolCall(tc) => {
                    md.push_str(&format!("- **Tool:** `{}` (`{}`)\n\n", tc.title, tc.input_preview));
                }
                ChatItem::Assistant { text, agent, .. } => {
                    md.push_str(&format!("## Assistant ({agent})\n\n{text}\n\n"));
                }
                ChatItem::System { text, .. } => {
                    md.push_str(&format!("*System: {text}*\n\n"));
                }
            }
        }

        let target = if let Some(p) = custom_path {
            let pb = PathBuf::from(p);
            if pb.is_absolute() {
                pb
            } else {
                cwd.join(pb)
            }
        } else {
            cwd.join(format!(
                "kiro-session-{}.md",
                chrono::Local::now().format("%Y%m%d-%H%M%S")
            ))
        };

        match fs::write(&target, md) {
            Ok(()) => self.set_toast(format!("Exported transcript to {}", target.display()), false),
            Err(err) => self.set_toast(format!("Export failed: {err}"), true),
        }
    }

    pub fn shutdown(&mut self) {
        self.save_workspace_state();
        self.sessions.shutdown_all();
        self.ptys.shutdown_all();
    }
}

fn strip_ansi_codes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                let _ = chars.next();
                while let Some(nc) = chars.next() {
                    if ('@'..='~').contains(&nc) {
                        break;
                    }
                }
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}
