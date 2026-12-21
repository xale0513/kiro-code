use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use crate::config::AppConfig;

pub struct KiroWatcher {
    watcher: RecommendedWatcher,
    watched: Vec<PathBuf>,
}

impl KiroWatcher {
    /// Watches ONLY lightweight config subdirectories (NEVER `~/.kiro/logs` or `~/.kiro/sessions`!).
    pub fn start(initial_worktree: &Path, notify_tx: mpsc::UnboundedSender<()>) -> Option<Self> {
        let (raw_tx, mut raw_rx) = mpsc::unbounded_channel::<()>();

        let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(ev) = res {
                // Ignore pure access/metadata events
                if matches!(
                    ev.kind,
                    notify::EventKind::Create(_)
                        | notify::EventKind::Modify(_)
                        | notify::EventKind::Remove(_)
                ) {
                    let _ = raw_tx.send(());
                }
            }
        })
        .ok()?;

        tokio::spawn(async move {
            let mut last_emit = Instant::now() - Duration::from_secs(5);
            while raw_rx.recv().await.is_some() {
                // Coalesce bursts of file saves into at most 1 rescan per 1.2s
                tokio::time::sleep(Duration::from_millis(250)).await;
                while raw_rx.try_recv().is_ok() {}
                if last_emit.elapsed() >= Duration::from_millis(1000) {
                    last_emit = Instant::now();
                    if notify_tx.send(()).is_err() {
                        break;
                    }
                }
            }
        });

        let mut this = Self {
            watcher,
            watched: Vec::new(),
        };

        let global = AppConfig::kiro_global_dir();
        for sub in ["settings", "agents", "skills", "steering", "hooks"] {
            this.add_path(global.join(sub));
        }
        this.watch_worktree(initial_worktree);
        Some(this)
    }

    pub fn watch_worktree(&mut self, worktree: &Path) {
        let local_kiro = worktree.join(".kiro");
        for sub in ["settings", "agents", "skills", "steering", "hooks"] {
            self.add_path(local_kiro.join(sub));
        }
    }

    pub fn add_path(&mut self, path: PathBuf) {
        if path.exists()
            && !self.watched.contains(&path)
            && self.watcher.watch(&path, RecursiveMode::Recursive).is_ok()
        {
            self.watched.push(path);
        }
    }
}
