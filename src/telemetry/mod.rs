use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};

use crate::config::AppConfig;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageRecord {
    pub ts: DateTime<Utc>,
    pub repo: String,
    pub worktree: String,
    pub branch: String,
    pub session_id: String,
    pub agent: String,
    pub model: String,
    pub credits: f64,
    pub context_pct: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct TelemetryStore {
    file_path: PathBuf,
    pub launch_credits: f64,
    pub today_credits: f64,
    pub repo_total_credits: f64,
    pub by_worktree: HashMap<String, f64>,
    pub by_agent: HashMap<String, f64>,
    pub recent_turns: VecDeque<UsageRecord>,
    repo_key: String,
}

impl TelemetryStore {
    pub fn load(repo_root: &Path) -> Self {
        let file_path = AppConfig::data_dir().join("usage.jsonl");
        let repo_key = repo_root.to_string_lossy().to_string();
        let mut store = Self {
            file_path,
            launch_credits: 0.0,
            today_credits: 0.0,
            repo_total_credits: 0.0,
            by_worktree: HashMap::new(),
            by_agent: HashMap::new(),
            recent_turns: VecDeque::with_capacity(64),
            repo_key,
        };
        store.reload_existing();
        store
    }

    fn reload_existing(&mut self) {
        let Ok(file) = fs::File::open(&self.file_path) else {
            return;
        };
        let today = Local::now().date_naive();
        let reader = BufReader::new(file);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(rec) = serde_json::from_str::<UsageRecord>(trimmed) else {
                continue;
            };
            let rec_local_date = rec.ts.with_timezone(&Local).date_naive();
            if rec_local_date == today {
                self.today_credits += rec.credits;
            }
            if rec.repo == self.repo_key {
                self.repo_total_credits += rec.credits;
                *self.by_worktree.entry(rec.worktree.clone()).or_insert(0.0) += rec.credits;
                *self.by_agent.entry(rec.agent.clone()).or_insert(0.0) += rec.credits;
                if self.recent_turns.len() >= 60 {
                    self.recent_turns.pop_front();
                }
                self.recent_turns.push_back(rec);
            }
        }
    }

    pub fn record_turn(&mut self, rec: UsageRecord) {
        if rec.credits > 0.0 {
            self.launch_credits += rec.credits;
            self.today_credits += rec.credits;
            self.repo_total_credits += rec.credits;
            *self.by_worktree.entry(rec.worktree.clone()).or_insert(0.0) += rec.credits;
            *self.by_agent.entry(rec.agent.clone()).or_insert(0.0) += rec.credits;
        }
        if self.recent_turns.len() >= 60 {
            self.recent_turns.pop_front();
        }
        self.recent_turns.push_back(rec.clone());

        if let Some(parent) = self.file_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file_path)
            && let Ok(json) = serde_json::to_string(&rec)
        {
            let _ = writeln!(f, "{json}");
        }
    }

    pub fn worktree_historical_credits(&self, worktree_path: &Path) -> f64 {
        let key = worktree_path.to_string_lossy();
        self.by_worktree.get(key.as_ref()).copied().unwrap_or(0.0)
    }
}
