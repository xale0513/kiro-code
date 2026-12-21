use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::Instant;

use chrono::{DateTime, Local};

use crate::acp::{
    AcpConfigOption, AcpModeInfo, ContextBreakdown, FileDiff, FrameDirection, JsonRpcId,
    McpRuntimeStatus, PermissionOptionInfo, PlanStep, PowerItem, RemoteSlashCommand,
    SavedSessionSummary, SessionEvent, SkillRuntimeItem, SteeringRuntimeDoc, ToolStatus,
    ToolTagInfo,
};
use crate::config::EnginePreference;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    NotStarted,
    Starting,
    Idle,
    Running,
    WaitingPermission,
    Error,
    Stopped,
}

impl SessionStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::NotStarted => "not started",
            Self::Starting => "starting",
            Self::Idle => "idle",
            Self::Running => "running",
            Self::WaitingPermission => "waiting perm",
            Self::Error => "error",
            Self::Stopped => "stopped",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ToolCallEntry {
    pub id: String,
    pub title: String,
    pub name: String,
    pub mcp_server: Option<String>,
    pub kind: String,
    pub status: ToolStatus,
    pub input_preview: String,
    pub output_preview: Option<String>,
    pub diff: Option<FileDiff>,
    pub started_at: Instant,
    pub duration_ms: Option<u64>,
    pub collapsed: bool,
}

#[derive(Debug, Clone)]
pub enum ChatItem {
    User {
        text: String,
        ts: DateTime<Local>,
    },
    Assistant {
        text: String,
        agent: String,
        streaming: bool,
    },
    Thought {
        text: String,
        collapsed: bool,
        streaming: bool,
        started_at: Instant,
        duration_ms: Option<u64>,
    },
    ToolCall(ToolCallEntry),
    System {
        text: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone)]
pub struct PendingPermission {
    pub rpc_id: JsonRpcId,
    pub tool_call_id: Option<String>,
    pub title: String,
    pub detail: String,
    pub options: Vec<PermissionOptionInfo>,
}

impl PendingPermission {
    pub fn pick_option_id(&self, action: PermissionChoice) -> Option<String> {
        match action {
            PermissionChoice::AllowOnce => self
                .options
                .iter()
                .find(|o| o.kind.contains("allow_once") || o.option_id.contains("allow_once"))
                .or_else(|| self.options.iter().find(|o| o.kind.contains("allow")))
                .or_else(|| self.options.first())
                .map(|o| o.option_id.clone()),
            PermissionChoice::AllowAlways => self
                .options
                .iter()
                .find(|o| {
                    o.kind.contains("allow_always")
                        || o.option_id.contains("always")
                        || o.option_id.contains("session")
                        || o.option_id.contains("trust")
                })
                .or_else(|| self.options.iter().find(|o| o.kind.contains("allow")))
                .or_else(|| self.options.first())
                .map(|o| o.option_id.clone()),
            PermissionChoice::Deny => self
                .options
                .iter()
                .find(|o| {
                    o.kind.contains("reject")
                        || o.kind.contains("deny")
                        || o.option_id.contains("reject")
                        || o.option_id.contains("deny")
                })
                .or_else(|| self.options.last())
                .map(|o| o.option_id.clone()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionChoice {
    AllowOnce,
    AllowAlways,
    Deny,
}

#[derive(Debug, Clone)]
pub struct RawLogEntry {
    pub ts: DateTime<Local>,
    pub direction: FrameDirection,
    pub line: String,
}

#[derive(Debug, Clone)]
pub struct SessionState {
    pub worktree_path: PathBuf,
    pub engine: EnginePreference,
    pub status: SessionStatus,
    pub acp_session_id: Option<String>,
    pub log_dir: Option<String>,
    pub current_agent: String,
    pub current_model: String,
    pub current_effort: String,
    pub autopilot: bool,
    pub modes: Vec<AcpModeInfo>,
    pub config_options: Vec<AcpConfigOption>,
    pub messages: Vec<ChatItem>,
    pub pending_permissions: VecDeque<PendingPermission>,
    pub plan_steps: Vec<PlanStep>,
    pub mcp_runtime: Vec<McpRuntimeStatus>,
    pub tool_tags: Vec<ToolTagInfo>,
    pub tool_call_counts: HashMap<String, usize>,
    pub mcp_call_counts: HashMap<String, usize>,
    pub runtime_skills: Vec<SkillRuntimeItem>,
    pub runtime_steering: Vec<SteeringRuntimeDoc>,
    pub runtime_powers: Vec<PowerItem>,
    pub active_subagents: Vec<String>,
    pub remote_commands: Vec<RemoteSlashCommand>,
    pub saved_sessions: Vec<SavedSessionSummary>,
    pub warnings: Vec<String>,
    pub session_credits: f64,
    pub turn_accumulated_credits: f64,
    pub last_turn_credits: f64,
    pub context_pct: f32,
    pub breakdown: Option<ContextBreakdown>,
    pub turn_started_at: Option<Instant>,
    pub last_turn_duration_ms: Option<u64>,
    pub chat_scroll: usize,
    pub chat_max_scroll: usize,
    pub follow_bottom: bool,
    pub verbose_expanded: bool,
    pub selected_block_idx: Option<usize>,
    pub unread_attention: bool,
    pub mcp_restart_needed: bool,
    pub raw_logs: VecDeque<RawLogEntry>,
}

impl SessionState {
    pub fn new(worktree_path: PathBuf, engine: EnginePreference) -> Self {
        Self {
            worktree_path,
            engine,
            status: SessionStatus::NotStarted,
            acp_session_id: None,
            log_dir: None,
            current_agent: "default".to_string(),
            current_model: "auto".to_string(),
            current_effort: "-".to_string(),
            autopilot: true,
            modes: Vec::new(),
            config_options: Vec::new(),
            messages: Vec::new(),
            pending_permissions: VecDeque::new(),
            plan_steps: Vec::new(),
            mcp_runtime: Vec::new(),
            tool_tags: Vec::new(),
            tool_call_counts: HashMap::new(),
            mcp_call_counts: HashMap::new(),
            runtime_skills: Vec::new(),
            runtime_steering: Vec::new(),
            runtime_powers: Vec::new(),
            active_subagents: Vec::new(),
            remote_commands: Vec::new(),
            saved_sessions: Vec::new(),
            warnings: Vec::new(),
            session_credits: 0.0,
            turn_accumulated_credits: 0.0,
            last_turn_credits: 0.0,
            context_pct: 0.0,
            breakdown: None,
            turn_started_at: None,
            last_turn_duration_ms: None,
            chat_scroll: 0,
            chat_max_scroll: 0,
            follow_bottom: true,
            verbose_expanded: false,
            selected_block_idx: None,
            unread_attention: false,
            mcp_restart_needed: false,
            raw_logs: VecDeque::with_capacity(300),
        }
    }

    pub fn push_system(&mut self, text: impl Into<String>, is_error: bool) {
        self.messages.push(ChatItem::System {
            text: text.into(),
            is_error,
        });
    }

    pub fn scroll_up(&mut self, delta: usize) {
        let base = self.chat_scroll.min(self.chat_max_scroll);
        self.chat_scroll = base.saturating_sub(delta);
        if self.chat_scroll < self.chat_max_scroll {
            self.follow_bottom = false;
        }
    }

    pub fn scroll_down(&mut self, delta: usize) {
        let next = self.chat_scroll.saturating_add(delta);
        if next >= self.chat_max_scroll {
            self.chat_scroll = self.chat_max_scroll;
            self.follow_bottom = true;
        } else {
            self.chat_scroll = next;
        }
    }

    pub fn scroll_to_top(&mut self) {
        self.chat_scroll = 0;
        if self.chat_max_scroll > 0 {
            self.follow_bottom = false;
        }
    }

    pub fn scroll_to_bottom(&mut self) {
        self.chat_scroll = self.chat_max_scroll;
        self.follow_bottom = true;
    }

    pub fn push_user_prompt(&mut self, text: String) {
        self.finish_streaming_blocks();
        self.messages.push(ChatItem::User {
            text,
            ts: Local::now(),
        });
        self.status = SessionStatus::Running;
        self.turn_started_at = Some(Instant::now());
        self.turn_accumulated_credits = 0.0;
        self.follow_bottom = true;
    }

    fn finish_streaming_blocks(&mut self) {
        for msg in self.messages.iter_mut().rev() {
            match msg {
                ChatItem::Assistant { streaming, .. } if *streaming => {
                    *streaming = false;
                }
                ChatItem::Thought {
                    streaming,
                    started_at,
                    duration_ms,
                    ..
                } if *streaming => {
                    *streaming = false;
                    if duration_ms.is_none() {
                        *duration_ms = Some(started_at.elapsed().as_millis() as u64);
                    }
                }
                _ => {}
            }
        }
    }

    /// Applies an event from `SessionActor`. Returns `Some(turn_credits)` when a turn finishes
    /// so the app can persist telemetry and trigger notifications.
    pub fn apply_event(&mut self, ev: SessionEvent, is_focused_worktree: bool) -> Option<f64> {
        let mut finished_turn_credits = None;
        match ev {
            SessionEvent::Initialized { engine, log_dir } => {
                self.engine = engine;
                self.log_dir = log_dir;
            }
            SessionEvent::SessionCreated {
                session_id,
                current_mode,
                modes,
                config_options,
            } => {
                self.acp_session_id = Some(session_id);
                if let Some(m) = current_mode {
                    self.current_agent = m;
                }
                if !modes.is_empty() {
                    self.modes = modes;
                }
                if !config_options.is_empty() {
                    self.sync_from_config_options(config_options);
                }
                self.status = SessionStatus::Idle;
                self.mcp_restart_needed = false;
            }
            SessionEvent::TextDelta(delta) => {
                if self.status != SessionStatus::WaitingPermission {
                    self.status = SessionStatus::Running;
                }
                // Close any active streaming thought block before starting/appending assistant reply
                if let Some(ChatItem::Thought {
                    streaming,
                    started_at,
                    duration_ms,
                    ..
                }) = self.messages.last_mut()
                    && *streaming
                {
                    *streaming = false;
                    *duration_ms = Some(started_at.elapsed().as_millis() as u64);
                }
                let agent = self.current_agent.clone();
                if let Some(ChatItem::Assistant {
                    text,
                    streaming: true,
                    ..
                }) = self.messages.last_mut()
                {
                    text.push_str(&delta);
                } else {
                    self.messages.push(ChatItem::Assistant {
                        text: delta,
                        agent,
                        streaming: true,
                    });
                }
            }
            SessionEvent::ThoughtDelta(delta) => {
                // Ignore Kiro's trailing encrypted signature placeholder `"..."` after real output
                if delta.trim() == "..."
                    && self.messages.iter().rev().take(3).any(|m| {
                        matches!(m, ChatItem::Thought { .. } | ChatItem::Assistant { .. })
                    })
                {
                    return None;
                }
                if self.status != SessionStatus::WaitingPermission {
                    self.status = SessionStatus::Running;
                }
                if let Some(ChatItem::Thought {
                    text,
                    streaming: true,
                    ..
                }) = self.messages.last_mut()
                {
                    text.push_str(&delta);
                } else {
                    self.finish_streaming_blocks();
                    self.messages.push(ChatItem::Thought {
                        text: delta,
                        collapsed: false,
                        streaming: true,
                        started_at: Instant::now(),
                        duration_ms: None,
                    });
                }
            }
            SessionEvent::UserReplayDelta(delta) => {
                self.finish_streaming_blocks();
                if let Some(ChatItem::User { text, .. }) = self.messages.last_mut() {
                    text.push_str(&delta);
                } else {
                    self.messages.push(ChatItem::User {
                        text: delta,
                        ts: Local::now(),
                    });
                }
            }
            SessionEvent::ToolCallStarted {
                id,
                title,
                name,
                mcp_server,
                kind,
                status,
                input_preview,
                diff,
            } => {
                self.finish_streaming_blocks();
                let count_key = if let Some(srv) = &mcp_server {
                    *self.mcp_call_counts.entry(srv.clone()).or_insert(0) += 1;
                    format!("mcp:{srv}/{name}")
                } else {
                    name.clone()
                };
                *self.tool_call_counts.entry(count_key).or_insert(0) += 1;

                // Update in place if same toolCallId already exists
                if let Some(ChatItem::ToolCall(tc)) = self
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| matches!(m, ChatItem::ToolCall(t) if t.id == id))
                {
                    tc.title = title;
                    tc.status = status;
                    if !input_preview.is_empty() {
                        tc.input_preview = input_preview;
                    }
                    if diff.is_some() {
                        tc.diff = diff;
                    }
                } else {
                    let has_diff = diff.is_some();
                    self.messages.push(ChatItem::ToolCall(ToolCallEntry {
                        id,
                        title,
                        name,
                        mcp_server,
                        kind,
                        status,
                        input_preview,
                        output_preview: None,
                        diff,
                        started_at: Instant::now(),
                        duration_ms: None,
                        collapsed: !has_diff,
                    }));
                }
            }
            SessionEvent::ToolCallUpdated {
                id,
                title,
                status,
                output_preview,
                diff,
            } => {
                if let Some(ChatItem::ToolCall(tc)) = self
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| matches!(m, ChatItem::ToolCall(t) if t.id == id))
                {
                    if let Some(t) = title {
                        tc.title = t;
                    }
                    if let Some(st) = status {
                        tc.status = st;
                        if matches!(st, ToolStatus::Completed | ToolStatus::Failed)
                            && tc.duration_ms.is_none()
                        {
                            tc.duration_ms = Some(tc.started_at.elapsed().as_millis() as u64);
                        }
                    }
                    if let Some(out) = output_preview {
                        tc.output_preview = Some(out);
                    }
                    if let Some(d) = diff {
                        tc.diff = Some(d);
                        tc.collapsed = false;
                    }
                }
            }
            SessionEvent::PlanUpdated(steps) => {
                self.plan_steps = steps;
            }
            SessionEvent::PermissionRequested {
                rpc_id,
                tool_call_id,
                title,
                detail,
                options,
            } => {
                self.pending_permissions.push_back(PendingPermission {
                    rpc_id,
                    tool_call_id,
                    title,
                    detail,
                    options,
                });
                self.status = SessionStatus::WaitingPermission;
                if !is_focused_worktree {
                    self.unread_attention = true;
                }
            }
            SessionEvent::MetadataUpdated {
                credits_delta,
                credits_total,
                context_pct,
                breakdown,
            } => {
                self.apply_credits_update(credits_delta, credits_total);
                if let Some(pct) = context_pct {
                    self.context_pct = pct;
                }
                if let Some(bd) = breakdown {
                    // Propagate matched context files to runtime_skills!
                    for skill in &mut self.runtime_skills {
                        if let Some((_, tok, matched)) = bd
                            .matched_files
                            .iter()
                            .find(|(path, _, _)| path.contains(&skill.name))
                        {
                            skill.matched = *matched;
                            skill.tokens = *tok;
                        }
                    }
                    self.context_pct = bd.usage_pct;
                    self.breakdown = Some(bd);
                }
            }
            SessionEvent::McpStatusSnapshot(list) => {
                self.mcp_runtime = list;
            }
            SessionEvent::McpSingleServerUpdate {
                name,
                status,
                error,
            } => {
                if let Some(existing) = self.mcp_runtime.iter_mut().find(|s| s.name == name) {
                    existing.status = status;
                    existing.error = error;
                } else {
                    self.mcp_runtime.push(McpRuntimeStatus {
                        name,
                        status,
                        scope: "runtime".to_string(),
                        tools: Vec::new(),
                        error,
                    });
                }
            }
            SessionEvent::ToolsChanged(tags) => {
                self.tool_tags = tags;
            }
            SessionEvent::SteeringChanged(docs) => {
                self.runtime_steering = docs;
            }
            SessionEvent::SkillsChanged(items) => {
                self.runtime_skills = items;
            }
            SessionEvent::PowersChanged(powers) => {
                self.runtime_powers = powers;
            }
            SessionEvent::SubagentsChanged(subs) => {
                self.active_subagents = subs;
            }
            SessionEvent::CurrentModeChanged(mode_id) => {
                self.current_agent = mode_id;
            }
            SessionEvent::ConfigOptionsUpdated(opts) => {
                self.sync_from_config_options(opts);
            }
            SessionEvent::AvailableCommandsUpdated(cmds) => {
                self.remote_commands = cmds;
            }
            SessionEvent::SessionsListUpdated(list) => {
                self.saved_sessions = list;
            }
            SessionEvent::ConfigWarning(msg) => {
                if !self.warnings.contains(&msg) {
                    self.warnings.push(msg);
                }
            }
            SessionEvent::TurnFinished {
                stop_reason,
                duration_ms,
                credits_delta,
                credits_total,
            } => {
                self.finish_streaming_blocks();
                if stop_reason == "cancelled" {
                    self.push_system("Turn cancelled.", false);
                } else if stop_reason != "end_turn" && !stop_reason.is_empty() {
                    self.push_system(
                        format!(
                            "Turn ended ({stop_reason}) in {}",
                            self.worktree_path.display()
                        ),
                        false,
                    );
                }
                self.apply_credits_update(credits_delta, credits_total);
                self.last_turn_credits = self.turn_accumulated_credits;
                finished_turn_credits = Some(self.turn_accumulated_credits);
                self.turn_accumulated_credits = 0.0;
                self.last_turn_duration_ms = Some(duration_ms);
                self.turn_started_at = None;
                self.status = if self.pending_permissions.is_empty() {
                    SessionStatus::Idle
                } else {
                    SessionStatus::WaitingPermission
                };
                if !is_focused_worktree {
                    self.unread_attention = true;
                }
            }
            SessionEvent::ProcessExited { code } => {
                self.finish_streaming_blocks();
                self.pending_permissions.clear();
                self.turn_started_at = None;
                if self.status != SessionStatus::Stopped {
                    self.status = match code {
                        Some(0) | None => SessionStatus::Stopped,
                        Some(_) => SessionStatus::Error,
                    };
                }
            }
            SessionEvent::RawLog { direction, line } => {
                if self.raw_logs.len() >= 300 {
                    self.raw_logs.pop_front();
                }
                self.raw_logs.push_back(RawLogEntry {
                    ts: Local::now(),
                    direction,
                    line,
                });
            }
            SessionEvent::Error(err) => {
                self.finish_streaming_blocks();
                self.turn_started_at = None;
                self.status = SessionStatus::Error;
                self.push_system(err, true);
                if !is_focused_worktree {
                    self.unread_attention = true;
                }
            }
        }
        finished_turn_credits
    }

    fn apply_credits_update(&mut self, credits_delta: Option<f64>, credits_total: Option<f64>) {
        if let Some(total) = credits_total {
            if total > self.session_credits {
                let diff = total - self.session_credits;
                self.turn_accumulated_credits += diff;
                self.session_credits = total;
            }
        } else if let Some(delta) = credits_delta
            && delta > 0.0
        {
            self.session_credits += delta;
            self.turn_accumulated_credits += delta;
        }
    }

    fn sync_from_config_options(&mut self, opts: Vec<AcpConfigOption>) {
        for opt in &opts {
            let id_lower = opt.id.to_lowercase();
            let cat_lower = opt.category.to_lowercase();
            if cat_lower == "mode" || id_lower == "mode" || id_lower == "agent" {
                if !opt.current_value.is_empty() {
                    self.current_agent = opt.current_value.clone();
                }
            } else if cat_lower == "model" || id_lower.contains("model") {
                if !opt.current_value.is_empty() {
                    self.current_model = opt.current_value.clone();
                }
            } else if id_lower == "autopilot" {
                self.autopilot = opt.current_value == "on" || opt.current_value == "true";
            } else if cat_lower.contains("thought")
                || id_lower.contains("effort")
                || id_lower.contains("thought")
                || id_lower.contains("reasoning")
            {
                if !opt.current_value.is_empty() {
                    self.current_effort = opt.current_value.clone();
                }
            }
        }
        self.config_options = opts;
    }

    pub fn toggle_verbose_all(&mut self) -> bool {
        self.verbose_expanded = !self.verbose_expanded;
        let expand = self.verbose_expanded;
        for item in &mut self.messages {
            match item {
                ChatItem::ToolCall(tc) => tc.collapsed = !expand,
                ChatItem::Thought { collapsed, .. } => *collapsed = !expand,
                _ => {}
            }
        }
        expand
    }

    pub fn toggle_collapse_last_or_selected(&mut self) {
        let target_idx = self.selected_block_idx.or_else(|| {
            self.messages.iter().rposition(|m| {
                matches!(m, ChatItem::ToolCall(_) | ChatItem::Thought { .. })
            })
        });
        if let Some(idx) = target_idx
            && let Some(item) = self.messages.get_mut(idx)
        {
            match item {
                ChatItem::ToolCall(tc) => tc.collapsed = !tc.collapsed,
                ChatItem::Thought { collapsed, .. } => *collapsed = !*collapsed,
                _ => {}
            }
        }
    }
}
