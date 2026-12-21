use std::collections::HashMap;
use std::path::Path;

use tokio::sync::mpsc;

use crate::acp::transport::SpawnOptions;
use crate::config::{AppConfig, EnginePreference};
use crate::session::actor::{ActorCmd, RoutedSessionEvent, spawn_session_actor};
use crate::session::state::{PermissionChoice, SessionState, SessionStatus};
use crate::workspace::{EnvironmentEntry, SavedChatTab};

#[derive(Debug, Clone)]
pub struct ChatTabEntry {
    pub id: u64,
    pub title: String,
    pub saved_acp_session_id: Option<String>,
    pub saved_agent: Option<String>,
    pub saved_model: Option<String>,
    pub saved_effort: Option<String>,
}

pub struct SessionManager {
    pub states: HashMap<u64, SessionState>,
    actors: HashMap<u64, mpsc::UnboundedSender<ActorCmd>>,
    /// Ordered list of chat tabs per `env_id` (supports multiple `Branch` envs sharing one `cwd`!).
    pub env_tabs: HashMap<String, Vec<ChatTabEntry>>,
    /// Currently selected chat tab ID per `env_id`.
    pub active_tab: HashMap<String, u64>,
    /// Tracks which chat tabs have already had their saved `acp_session_id` loaded.
    loaded_saved: std::collections::HashSet<u64>,
    next_id: u64,
    event_tx: mpsc::UnboundedSender<RoutedSessionEvent>,
}

impl SessionManager {
    pub fn new(event_tx: mpsc::UnboundedSender<RoutedSessionEvent>) -> Self {
        Self {
            states: HashMap::new(),
            actors: HashMap::new(),
            env_tabs: HashMap::new(),
            active_tab: HashMap::new(),
            loaded_saved: std::collections::HashSet::new(),
            next_id: 1,
            event_tx,
        }
    }

    pub fn tabs_for_env(&self, env_id: &str) -> &[ChatTabEntry] {
        self.env_tabs.get(env_id).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn active_tab_id(&self, env_id: &str) -> Option<u64> {
        self.active_tab.get(env_id).copied()
    }

    /// Lazily hydrates saved chat tabs from `state.json` WITHOUT spawning `kiro-cli acp` processes.
    pub fn hydrate_env_tabs(&mut self, env: &EnvironmentEntry, engine: EnginePreference) {
        if self.env_tabs.contains_key(&env.id) {
            return;
        }
        let mut created_ids = Vec::new();
        let saved_list = if env.chats.is_empty() {
            vec![SavedChatTab {
                title: "Chat #1".to_string(),
                acp_session_id: None,
                agent: None,
                model: None,
                effort: None,
            }]
        } else {
            env.chats.clone()
        };

        let mut entries = Vec::with_capacity(saved_list.len());
        for sc in saved_list {
            let id = self.next_id;
            self.next_id += 1;
            let mut st = SessionState::new(env.path.clone(), engine);
            if let Some(a) = &sc.agent {
                st.current_agent = a.clone();
            }
            if let Some(m) = &sc.model {
                st.current_model = m.clone();
            }
            if let Some(e) = &sc.effort {
                st.current_effort = e.clone();
            }
            st.acp_session_id = sc.acp_session_id.clone();
            self.states.insert(id, st);
            entries.push(ChatTabEntry {
                id,
                title: sc.title,
                saved_acp_session_id: sc.acp_session_id,
                saved_agent: sc.agent,
                saved_model: sc.model,
                saved_effort: sc.effort,
            });
            created_ids.push(id);
        }

        let active_idx = env.active_chat_idx.min(created_ids.len().saturating_sub(1));
        if let Some(&aid) = created_ids.get(active_idx) {
            self.active_tab.insert(env.id.clone(), aid);
        }
        self.env_tabs.insert(env.id.clone(), entries);
    }

    pub fn export_env_tabs(&self, env_id: &str) -> (Vec<SavedChatTab>, usize) {
        let tabs = self.tabs_for_env(env_id);
        let active_id = self.active_tab_id(env_id);
        let mut active_idx = 0;
        let mut out = Vec::with_capacity(tabs.len());
        for (i, t) in tabs.iter().enumerate() {
            if Some(t.id) == active_id {
                active_idx = i;
            }
            let st = self.states.get(&t.id);
            let acp_sid = st
                .and_then(|s| s.acp_session_id.clone())
                .or_else(|| t.saved_acp_session_id.clone());
            let agent = st
                .map(|s| s.current_agent.clone())
                .filter(|a| a != "default")
                .or_else(|| t.saved_agent.clone());
            let model = st
                .map(|s| s.current_model.clone())
                .filter(|m| m != "auto")
                .or_else(|| t.saved_model.clone());
            let effort = st
                .map(|s| s.current_effort.clone())
                .filter(|e| e != "-")
                .or_else(|| t.saved_effort.clone());
            out.push(SavedChatTab {
                title: t.title.clone(),
                acp_session_id: acp_sid,
                agent,
                model,
                effort,
            });
        }
        (out, active_idx)
    }

    pub fn ensure_default_tab(&mut self, env_id: &str, cwd: &Path, engine: EnginePreference) -> u64 {
        if let Some(id) = self.active_tab.get(env_id).copied()
            && self.states.contains_key(&id)
        {
            return id;
        }
        self.create_chat_tab(env_id, cwd, engine, None)
    }

    pub fn create_chat_tab(
        &mut self,
        env_id: &str,
        cwd: &Path,
        engine: EnginePreference,
        title: Option<String>,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;

        let tabs = self.env_tabs.entry(env_id.to_string()).or_default();
        let tab_num = tabs.len() + 1;
        let label = title
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("Chat #{tab_num}"));
        tabs.push(ChatTabEntry {
            id,
            title: label,
            saved_acp_session_id: None,
            saved_agent: None,
            saved_model: None,
            saved_effort: None,
        });
        self.states
            .insert(id, SessionState::new(cwd.to_path_buf(), engine));
        self.active_tab.insert(env_id.to_string(), id);
        id
    }

    pub fn select_chat_tab(&mut self, env_id: &str, chat_id: u64) -> bool {
        if self
            .env_tabs
            .get(env_id)
            .map(|tabs| tabs.iter().any(|t| t.id == chat_id))
            .unwrap_or(false)
        {
            self.active_tab.insert(env_id.to_string(), chat_id);
            if let Some(st) = self.states.get_mut(&chat_id) {
                st.unread_attention = false;
            }
            true
        } else {
            false
        }
    }

    pub fn rename_chat_tab(&mut self, env_id: &str, chat_id: u64, new_title: String) {
        let trimmed = new_title.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if let Some(tabs) = self.env_tabs.get_mut(env_id)
            && let Some(t) = tabs.iter_mut().find(|t| t.id == chat_id)
        {
            t.title = trimmed.clone();
        }
        self.rename_current_session(env_id, trimmed);
    }

    pub fn close_chat_tab(&mut self, env_id: &str, chat_id: u64) {
        let Some(tabs) = self.env_tabs.get_mut(env_id) else {
            return;
        };
        if tabs.len() <= 1 {
            return;
        }
        if let Some(pos) = tabs.iter().position(|t| t.id == chat_id) {
            tabs.remove(pos);
            if let Some(tx) = self.actors.remove(&chat_id) {
                let _ = tx.send(ActorCmd::Shutdown);
            }
            self.states.remove(&chat_id);
            self.loaded_saved.remove(&chat_id);
            if self.active_tab.get(env_id).copied() == Some(chat_id) {
                let next_idx = pos.min(tabs.len() - 1);
                let next_id = tabs[next_idx].id;
                self.active_tab.insert(env_id.to_string(), next_id);
            }
        }
    }

    pub fn remove_env_sessions(&mut self, env_id: &str) {
        if let Some(tabs) = self.env_tabs.remove(env_id) {
            for t in tabs {
                if let Some(tx) = self.actors.remove(&t.id) {
                    let _ = tx.send(ActorCmd::Shutdown);
                }
                self.states.remove(&t.id);
                self.loaded_saved.remove(&t.id);
            }
        }
        self.active_tab.remove(env_id);
    }

    pub fn env_id_for_chat(&self, chat_id: u64) -> Option<&str> {
        for (eid, tabs) in &self.env_tabs {
            if tabs.iter().any(|t| t.id == chat_id) {
                return Some(eid.as_str());
            }
        }
        None
    }

    pub fn ensure_state(
        &mut self,
        env_id: &str,
        cwd: &Path,
        engine: EnginePreference,
    ) -> &mut SessionState {
        let id = self.ensure_default_tab(env_id, cwd, engine);
        self.states.get_mut(&id).expect("default tab state exists")
    }

    pub fn get_state(&self, env_id: &str) -> Option<&SessionState> {
        let id = self.active_tab.get(env_id)?;
        self.states.get(id)
    }

    pub fn get_state_mut(&mut self, env_id: &str) -> Option<&mut SessionState> {
        let id = *self.active_tab.get(env_id)?;
        self.states.get_mut(&id)
    }

    pub fn get_state_by_id(&self, chat_id: u64) -> Option<&SessionState> {
        self.states.get(&chat_id)
    }

    pub fn get_state_by_id_mut(&mut self, chat_id: u64) -> Option<&mut SessionState> {
        self.states.get_mut(&chat_id)
    }

    pub fn is_alive(&self, chat_id: u64) -> bool {
        self.actors
            .get(&chat_id)
            .map(|tx| !tx.is_closed())
            .unwrap_or(false)
    }

    pub fn start_or_ensure_actor(
        &mut self,
        env_id: &str,
        cwd: &Path,
        cfg: &AppConfig,
        agent_override: Option<String>,
        model_override: Option<String>,
        effort_override: Option<String>,
    ) -> u64 {
        let chat_id = self.ensure_default_tab(env_id, cwd, cfg.engine);
        if self.is_alive(chat_id) {
            return chat_id;
        }

        let (saved_sid, saved_agent, saved_model, saved_effort) = self
            .env_tabs
            .get(env_id)
            .and_then(|tabs| tabs.iter().find(|t| t.id == chat_id))
            .map(|t| {
                (
                    t.saved_acp_session_id.clone(),
                    t.saved_agent.clone(),
                    t.saved_model.clone(),
                    t.saved_effort.clone(),
                )
            })
            .unwrap_or((None, None, None, None));

        let eff_agent = agent_override.or(saved_agent);
        let eff_model = model_override.or(saved_model);
        let eff_effort = effort_override.or(saved_effort);

        if let Some(state) = self.states.get_mut(&chat_id) {
            state.worktree_path = cwd.to_path_buf();
            state.status = SessionStatus::Starting;
            if let Some(a) = &eff_agent {
                state.current_agent = a.clone();
            }
            if let Some(m) = &eff_model {
                state.current_model = m.clone();
            }
            if let Some(e) = &eff_effort {
                state.current_effort = e.clone();
            }
        }

        let opts = SpawnOptions {
            kiro_bin: cfg.kiro_bin.clone(),
            engine: cfg.engine,
            workspace_trust: cfg.workspace_trust.clone(),
            v2_agent: eff_agent,
            v2_model: eff_model.clone(),
            v2_effort: eff_effort.clone(),
            v2_trust_all: cfg.trust_all_tools,
            v2_trust_tools: cfg.trust_tools.clone(),
        };
        let tx = spawn_session_actor(chat_id, cwd.to_path_buf(), opts, self.event_tx.clone());

        // Lazy restore: if this chat tab had a persisted Kiro session ID, load it automatically!
        if let Some(sid) = saved_sid
            && self.loaded_saved.insert(chat_id)
        {
            if let Some(st) = self.states.get_mut(&chat_id) {
                st.push_system(format!("Restoring saved session `{sid}`…"), false);
            }
            let _ = tx.send(ActorCmd::LoadSession(sid));
        }

        self.actors.insert(chat_id, tx);
        chat_id
    }

    pub fn stop_session(&mut self, env_id: &str) {
        if let Some(&chat_id) = self.active_tab.get(env_id) {
            if let Some(tx) = self.actors.remove(&chat_id) {
                let _ = tx.send(ActorCmd::Shutdown);
            }
            if let Some(st) = self.states.get_mut(&chat_id) {
                st.status = SessionStatus::Stopped;
                st.pending_permissions.clear();
                st.turn_started_at = None;
            }
        }
    }

    pub fn stop_all_for_env(&mut self, env_id: &str) {
        if let Some(tabs) = self.env_tabs.get(env_id) {
            for t in tabs {
                if let Some(tx) = self.actors.remove(&t.id) {
                    let _ = tx.send(ActorCmd::Shutdown);
                }
                if let Some(st) = self.states.get_mut(&t.id) {
                    st.status = SessionStatus::Stopped;
                    st.pending_permissions.clear();
                    st.turn_started_at = None;
                }
            }
        }
    }

    pub fn restart_session(
        &mut self,
        env_id: &str,
        cwd: &Path,
        cfg: &AppConfig,
        agent_override: Option<String>,
        model_override: Option<String>,
        effort_override: Option<String>,
    ) {
        let prev_agent = agent_override.or_else(|| {
            self.get_state(env_id)
                .map(|s| s.current_agent.clone())
                .filter(|a| a != "default")
        });
        let prev_model = model_override.or_else(|| {
            self.get_state(env_id)
                .map(|s| s.current_model.clone())
                .filter(|m| m != "auto")
        });
        let prev_effort = effort_override.or_else(|| {
            self.get_state(env_id)
                .map(|s| s.current_effort.clone())
                .filter(|e| e != "-")
        });

        self.stop_session(env_id);
        if let Some(&cid) = self.active_tab.get(env_id) {
            self.loaded_saved.insert(cid); // don't overwrite fresh restart unless user resumes
        }
        if let Some(st) = self.get_state_mut(env_id) {
            st.push_system("Session restarted.", false);
        }
        self.start_or_ensure_actor(env_id, cwd, cfg, prev_agent, prev_model, prev_effort);
    }

    pub fn send_prompt(&mut self, env_id: &str, cwd: &Path, cfg: &AppConfig, text: String) {
        let chat_id = self.start_or_ensure_actor(env_id, cwd, cfg, None, None, None);
        if let Some(st) = self.states.get_mut(&chat_id) {
            st.push_user_prompt(text.clone());
        }
        if let Some(tx) = self.actors.get(&chat_id) {
            let _ = tx.send(ActorCmd::Prompt(text));
        }
    }

    pub fn execute_remote_slash(
        &mut self,
        env_id: &str,
        cwd: &Path,
        cfg: &AppConfig,
        raw_cmd: String,
    ) {
        let chat_id = self.start_or_ensure_actor(env_id, cwd, cfg, None, None, None);
        if let Some(st) = self.states.get_mut(&chat_id) {
            st.push_user_prompt(raw_cmd.clone());
        }
        if let Some(tx) = self.actors.get(&chat_id) {
            let _ = tx.send(ActorCmd::ExecuteSlash(raw_cmd));
        }
    }

    pub fn start_fresh_session(&mut self, env_id: &str, cwd: &Path, cfg: &AppConfig) {
        let chat_id = self.start_or_ensure_actor(env_id, cwd, cfg, None, None, None);
        if let Some(st) = self.states.get_mut(&chat_id) {
            st.messages.clear();
            st.session_credits = 0.0;
            st.context_pct = 0.0;
            st.acp_session_id = None;
            st.push_system("Started a new Kiro session.", false);
        }
        if let Some(tx) = self.actors.get(&chat_id) {
            let _ = tx.send(ActorCmd::NewSession);
        }
    }

    pub fn fork_current_session(&mut self, env_id: &str, cwd: &Path, cfg: &AppConfig) {
        let chat_id = self.start_or_ensure_actor(env_id, cwd, cfg, None, None, None);
        if let Some(st) = self.states.get_mut(&chat_id) {
            st.push_system("Forking current Kiro session…", false);
        }
        if let Some(tx) = self.actors.get(&chat_id) {
            let _ = tx.send(ActorCmd::ForkSession);
        }
    }

    pub fn delete_saved_session(&self, env_id: &str, session_id: String) {
        if let Some(&chat_id) = self.active_tab.get(env_id)
            && let Some(tx) = self.actors.get(&chat_id)
        {
            let _ = tx.send(ActorCmd::DeleteSession(session_id));
        }
    }

    pub fn rename_current_session(&self, env_id: &str, title: String) {
        if let Some(&chat_id) = self.active_tab.get(env_id)
            && let Some(sid) = self
                .states
                .get(&chat_id)
                .and_then(|s| s.acp_session_id.clone())
            && let Some(tx) = self.actors.get(&chat_id)
        {
            let _ = tx.send(ActorCmd::RenameSession {
                session_id: sid,
                title,
            });
        }
    }

    pub fn recap_session(&mut self, env_id: &str, cwd: &Path, cfg: &AppConfig) {
        let chat_id = self.start_or_ensure_actor(env_id, cwd, cfg, None, None, None);
        if let Some(tx) = self.actors.get(&chat_id) {
            let _ = tx.send(ActorCmd::RecapSession);
        }
    }

    pub fn call_extension(
        &mut self,
        env_id: &str,
        cwd: &Path,
        cfg: &AppConfig,
        label: impl Into<String>,
        method: impl Into<String>,
        params: serde_json::Value,
    ) {
        let chat_id = self.start_or_ensure_actor(env_id, cwd, cfg, None, None, None);
        if let Some(tx) = self.actors.get(&chat_id) {
            let _ = tx.send(ActorCmd::CallExtension {
                label: label.into(),
                method: method.into(),
                params,
            });
        }
    }

    pub fn cancel_turn(&mut self, env_id: &str) {
        if let Some(&chat_id) = self.active_tab.get(env_id)
            && let Some(tx) = self.actors.get(&chat_id)
        {
            let _ = tx.send(ActorCmd::CancelTurn);
        }
    }

    pub fn answer_front_permission(&mut self, env_id: &str, choice: PermissionChoice) {
        let Some(&chat_id) = self.active_tab.get(env_id) else {
            return;
        };
        let Some(st) = self.states.get_mut(&chat_id) else {
            return;
        };
        let Some(perm) = st.pending_permissions.pop_front() else {
            return;
        };
        let option_id = perm.pick_option_id(choice);
        if st.pending_permissions.is_empty() && st.status == SessionStatus::WaitingPermission {
            st.status = SessionStatus::Running;
        }
        if let Some(tx) = self.actors.get(&chat_id) {
            let _ = tx.send(ActorCmd::AnswerPermission {
                rpc_id: perm.rpc_id,
                option_id,
            });
        }
    }

    pub fn switch_agent(&mut self, env_id: &str, cwd: &Path, cfg: &AppConfig, agent_id: String) {
        match cfg.engine {
            EnginePreference::V3 => {
                let chat_id = self.start_or_ensure_actor(
                    env_id,
                    cwd,
                    cfg,
                    Some(agent_id.clone()),
                    None,
                    None,
                );
                if let Some(tx) = self.actors.get(&chat_id) {
                    let _ = tx.send(ActorCmd::SetMode(agent_id.clone()));
                }
                if let Some(st) = self.states.get_mut(&chat_id) {
                    st.current_agent = agent_id.clone();
                    st.push_system(format!("Switched agent/mode to `{agent_id}`."), false);
                }
            }
            EnginePreference::V2 => {
                self.restart_session(env_id, cwd, cfg, Some(agent_id), None, None);
            }
        }
    }

    pub fn set_config_option(
        &mut self,
        env_id: &str,
        cwd: &Path,
        cfg: &AppConfig,
        config_id: String,
        value: String,
    ) {
        match cfg.engine {
            EnginePreference::V3 => {
                let chat_id = self.start_or_ensure_actor(env_id, cwd, cfg, None, None, None);
                if let Some(tx) = self.actors.get(&chat_id) {
                    let _ = tx.send(ActorCmd::SetConfigOption {
                        config_id: config_id.clone(),
                        value: value.clone(),
                    });
                }
                if let Some(st) = self.states.get_mut(&chat_id) {
                    if config_id == "mode" {
                        st.current_agent = value.clone();
                    } else if config_id.contains("model") {
                        st.current_model = value.clone();
                    } else if config_id.contains("effort") || config_id.contains("thought") {
                        st.current_effort = value.clone();
                    }
                    st.push_system(format!("Updated `{config_id}` -> `{value}`."), false);
                }
            }
            EnginePreference::V2 => {
                let model = config_id.contains("model").then(|| value.clone());
                let effort = (config_id.contains("effort") || config_id.contains("thought"))
                    .then(|| value.clone());
                self.restart_session(env_id, cwd, cfg, None, model, effort);
            }
        }
    }

    pub fn request_session_list(&self, env_id: &str) {
        if let Some(&chat_id) = self.active_tab.get(env_id)
            && let Some(tx) = self.actors.get(&chat_id)
        {
            let _ = tx.send(ActorCmd::ListSessions);
        }
    }

    pub fn resume_session(&mut self, env_id: &str, cwd: &Path, cfg: &AppConfig, session_id: String) {
        let chat_id = self.start_or_ensure_actor(env_id, cwd, cfg, None, None, None);
        self.loaded_saved.insert(chat_id);
        if let Some(st) = self.states.get_mut(&chat_id) {
            st.messages.clear();
            st.push_system(format!("Resuming session `{session_id}`..."), false);
        }
        if let Some(tx) = self.actors.get(&chat_id) {
            let _ = tx.send(ActorCmd::LoadSession(session_id));
        }
    }

    pub fn compact_context(&self, env_id: &str) {
        if let Some(&chat_id) = self.active_tab.get(env_id)
            && let Some(tx) = self.actors.get(&chat_id)
        {
            let _ = tx.send(ActorCmd::CompactContext);
        }
    }

    pub fn env_aggregate_status(&self, env_id: &str) -> SessionStatus {
        let Some(tabs) = self.env_tabs.get(env_id) else {
            return SessionStatus::NotStarted;
        };
        let mut best = SessionStatus::NotStarted;
        for t in tabs {
            if let Some(st) = self.states.get(&t.id) {
                match st.status {
                    SessionStatus::WaitingPermission => return SessionStatus::WaitingPermission,
                    SessionStatus::Running | SessionStatus::Starting => {
                        best = SessionStatus::Running;
                    }
                    SessionStatus::Error if best == SessionStatus::NotStarted => {
                        best = SessionStatus::Error;
                    }
                    SessionStatus::Idle
                        if matches!(best, SessionStatus::NotStarted | SessionStatus::Stopped) =>
                    {
                        best = SessionStatus::Idle;
                    }
                    SessionStatus::Stopped if best == SessionStatus::NotStarted => {
                        best = SessionStatus::Stopped;
                    }
                    _ => {}
                }
            }
        }
        best
    }

    pub fn env_total_credits(&self, env_id: &str) -> f64 {
        self.env_tabs
            .get(env_id)
            .map(|tabs| {
                tabs.iter()
                    .filter_map(|t| self.states.get(&t.id))
                    .map(|s| s.session_credits)
                    .sum()
            })
            .unwrap_or(0.0)
    }

    pub fn env_has_unread(&self, env_id: &str) -> bool {
        self.env_tabs
            .get(env_id)
            .map(|tabs| {
                tabs.iter()
                    .filter_map(|t| self.states.get(&t.id))
                    .any(|s| s.unread_attention)
            })
            .unwrap_or(false)
    }

    pub fn status_counts(&self) -> (usize, usize, usize, usize) {
        let mut running = 0;
        let mut perm = 0;
        let mut idle = 0;
        let mut err = 0;
        for st in self.states.values() {
            match st.status {
                SessionStatus::Running | SessionStatus::Starting => running += 1,
                SessionStatus::WaitingPermission => perm += 1,
                SessionStatus::Idle => idle += 1,
                SessionStatus::Error => err += 1,
                SessionStatus::NotStarted | SessionStatus::Stopped => {}
            }
        }
        (running, perm, idle, err)
    }

    pub fn update_saved_tab_session_id(&mut self, chat_id: u64, session_id: String) {
        for tabs in self.env_tabs.values_mut() {
            if let Some(t) = tabs.iter_mut().find(|t| t.id == chat_id) {
                t.saved_acp_session_id = Some(session_id);
                return;
            }
        }
    }

    pub fn shutdown_all(&mut self) {
        for (_, tx) in self.actors.drain() {
            let _ = tx.send(ActorCmd::Shutdown);
        }
    }
}
