use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::mpsc;

pub struct WorktreePty {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    pub parser: Arc<Mutex<vt100::Parser>>,
    size: (u16, u16),
}

impl WorktreePty {
    pub fn spawn(
        cwd: &Path,
        rows: u16,
        cols: u16,
        dirty_tx: mpsc::UnboundedSender<()>,
    ) -> Result<Self> {
        let rows = rows.max(6);
        let cols = cols.max(20);
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to open PTY")?;

        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
        let mut cmd = CommandBuilder::new(&shell);
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("failed to spawn shell `{shell}` in {}", cwd.display()))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone PTY reader")?;
        let writer = pair
            .master
            .take_writer()
            .context("failed to take PTY writer")?;

        let parser = Arc::new(Mutex::new(vt100::Parser::new(rows, cols, 2000)));
        let reader_parser = Arc::clone(&parser);

        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if let Ok(mut p) = reader_parser.lock() {
                            p.process(&buf[..n]);
                        }
                        let _ = dirty_tx.send(());
                    }
                }
            }
        });

        Ok(Self {
            master: pair.master,
            writer,
            child,
            parser,
            size: (rows, cols),
        })
    }

    pub fn resize_if_needed(&mut self, rows: u16, cols: u16) {
        let rows = rows.max(4);
        let cols = cols.max(12);
        if self.size == (rows, cols) {
            return;
        }
        self.size = (rows, cols);
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        if let Ok(mut p) = self.parser.lock() {
            p.set_size(rows, cols);
        }
    }

    pub fn send_bytes(&mut self, bytes: &[u8]) {
        if let Ok(mut p) = self.parser.lock() {
            p.set_scrollback(0);
        }
        let _ = self.writer.write_all(bytes);
        let _ = self.writer.flush();
    }

    pub fn send_key(&mut self, key: KeyEvent) {
        if let Some(seq) = key_event_to_pty_bytes(key) {
            self.send_bytes(&seq);
        }
    }

    pub fn scroll_history(&self, delta_up: isize) {
        if let Ok(mut p) = self.parser.lock() {
            let cur = p.screen().scrollback() as isize;
            let next = (cur + delta_up).max(0) as usize;
            p.set_scrollback(next);
        }
    }

    pub fn wants_mouse(&self) -> bool {
        self.parser
            .lock()
            .map(|p| p.screen().mouse_protocol_mode() != vt100::MouseProtocolMode::None)
            .unwrap_or(false)
    }

    pub fn in_alternate_screen(&self) -> bool {
        self.parser
            .lock()
            .map(|p| p.screen().alternate_screen())
            .unwrap_or(false)
    }

    /// Forwards a crossterm `MouseEvent` (with 0-based `rel_col`, `rel_row` inside the PTY rect)
    /// when the foreground app (e.g. `nvim`, `htop`, `lazygit`) has enabled mouse tracking.
    /// Returns `true` if the event was forwarded or consumed by the active protocol.
    pub fn send_mouse(&mut self, mouse: MouseEvent, rel_col: u16, rel_row: u16) -> bool {
        let (mode, encoding) = match self.parser.lock() {
            Ok(p) => (
                p.screen().mouse_protocol_mode(),
                p.screen().mouse_protocol_encoding(),
            ),
            Err(_) => return false,
        };
        if mode == vt100::MouseProtocolMode::None {
            return false;
        }

        let (base_code, is_release, is_motion) = match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => (0u8, false, false),
            MouseEventKind::Down(MouseButton::Middle) => (1u8, false, false),
            MouseEventKind::Down(MouseButton::Right) => (2u8, false, false),
            MouseEventKind::Up(MouseButton::Left) => (0u8, true, false),
            MouseEventKind::Up(MouseButton::Middle) => (1u8, true, false),
            MouseEventKind::Up(MouseButton::Right) => (2u8, true, false),
            MouseEventKind::Drag(MouseButton::Left) => (32u8, false, true),
            MouseEventKind::Drag(MouseButton::Middle) => (33u8, false, true),
            MouseEventKind::Drag(MouseButton::Right) => (34u8, false, true),
            MouseEventKind::Moved => (35u8, false, true),
            MouseEventKind::ScrollUp => (64u8, false, false),
            MouseEventKind::ScrollDown => (65u8, false, false),
            MouseEventKind::ScrollLeft => (66u8, false, false),
            MouseEventKind::ScrollRight => (67u8, false, false),
        };

        // Respect the requested tracking granularity.
        if is_release && mode == vt100::MouseProtocolMode::Press {
            return true;
        }
        if matches!(mouse.kind, MouseEventKind::Drag(_))
            && !matches!(
                mode,
                vt100::MouseProtocolMode::ButtonMotion | vt100::MouseProtocolMode::AnyMotion
            )
        {
            return true;
        }
        if matches!(mouse.kind, MouseEventKind::Moved)
            && mode != vt100::MouseProtocolMode::AnyMotion
        {
            return false;
        }

        let mut cb = base_code;
        if mouse.modifiers.contains(KeyModifiers::SHIFT) {
            cb |= 4;
        }
        if mouse.modifiers.contains(KeyModifiers::ALT) {
            cb |= 8;
        }
        if mouse.modifiers.contains(KeyModifiers::CONTROL) {
            cb |= 16;
        }

        let x = rel_col.saturating_add(1);
        let y = rel_row.saturating_add(1);

        let seq: Vec<u8> = match encoding {
            vt100::MouseProtocolEncoding::Sgr => {
                let suffix = if is_release { 'm' } else { 'M' };
                format!("\x1b[<{cb};{x};{y}{suffix}").into_bytes()
            }
            vt100::MouseProtocolEncoding::Utf8 | vt100::MouseProtocolEncoding::Default => {
                let code = if is_release { (cb & !3) | 3 } else { cb };
                let cx = x.min(223) as u8;
                let cy = y.min(223) as u8;
                let _ = is_motion;
                vec![0x1b, b'[', b'M', code.saturating_add(32), cx + 32, cy + 32]
            }
        };

        let _ = self.writer.write_all(&seq);
        let _ = self.writer.flush();
        true
    }

    pub fn send_scroll_fallback(&mut self, up: bool) {
        let seq: &[u8] = if up {
            b"\x1b[A\x1b[A\x1b[A"
        } else {
            b"\x1b[B\x1b[B\x1b[B"
        };
        let _ = self.writer.write_all(seq);
        let _ = self.writer.flush();
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }
}

#[derive(Debug, Clone)]
pub struct PtyTabEntry {
    pub id: u64,
    pub title: String,
}

pub struct PtyManager {
    terms: HashMap<u64, WorktreePty>,
    pub env_tabs: HashMap<String, Vec<PtyTabEntry>>,
    pub active_tab: HashMap<String, u64>,
    next_id: u64,
    dirty_tx: mpsc::UnboundedSender<()>,
}

impl PtyManager {
    pub fn new(dirty_tx: mpsc::UnboundedSender<()>) -> Self {
        Self {
            terms: HashMap::new(),
            env_tabs: HashMap::new(),
            active_tab: HashMap::new(),
            next_id: 1,
            dirty_tx,
        }
    }

    pub fn tabs_for_env(&self, env_id: &str) -> &[PtyTabEntry] {
        self.env_tabs.get(env_id).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn active_tab_id(&self, env_id: &str) -> Option<u64> {
        self.active_tab.get(env_id).copied()
    }

    pub fn create_tab(
        &mut self,
        env_id: &str,
        cwd: &Path,
        rows: u16,
        cols: u16,
        title: Option<String>,
    ) -> Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        let pty = WorktreePty::spawn(cwd, rows, cols, self.dirty_tx.clone())?;
        let tabs = self.env_tabs.entry(env_id.to_string()).or_default();
        let num = tabs.len() + 1;
        let label = title
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("Term #{num}"));
        tabs.push(PtyTabEntry { id, title: label });
        self.terms.insert(id, pty);
        self.active_tab.insert(env_id.to_string(), id);
        Ok(id)
    }

    pub fn hydrate_env_tab_placeholders(&mut self, env_id: &str, titles: &[String], active_idx: usize) {
        if self.env_tabs.contains_key(env_id) || titles.is_empty() {
            return;
        }
        let mut entries = Vec::with_capacity(titles.len());
        for t in titles {
            let id = self.next_id;
            self.next_id += 1;
            entries.push(PtyTabEntry {
                id,
                title: t.clone(),
            });
        }
        let aid = entries[active_idx.min(entries.len() - 1)].id;
        self.active_tab.insert(env_id.to_string(), aid);
        self.env_tabs.insert(env_id.to_string(), entries);
    }

    pub fn export_env_tabs(&self, env_id: &str) -> (Vec<String>, usize) {
        let tabs = self.tabs_for_env(env_id);
        let active_id = self.active_tab_id(env_id);
        let active_idx = tabs
            .iter()
            .position(|t| Some(t.id) == active_id)
            .unwrap_or(0);
        let titles = tabs.iter().map(|t| t.title.clone()).collect();
        (titles, active_idx)
    }

    pub fn select_tab(&mut self, env_id: &str, term_id: u64) -> bool {
        if self
            .env_tabs
            .get(env_id)
            .map(|tabs| tabs.iter().any(|t| t.id == term_id))
            .unwrap_or(false)
        {
            self.active_tab.insert(env_id.to_string(), term_id);
            true
        } else {
            false
        }
    }

    pub fn rename_tab(&mut self, env_id: &str, term_id: u64, new_title: String) {
        let trimmed = new_title.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(tabs) = self.env_tabs.get_mut(env_id)
            && let Some(t) = tabs.iter_mut().find(|t| t.id == term_id)
        {
            t.title = trimmed.to_string();
        }
    }

    pub fn close_tab(&mut self, env_id: &str, term_id: u64) {
        let Some(tabs) = self.env_tabs.get_mut(env_id) else {
            return;
        };
        if let Some(pos) = tabs.iter().position(|t| t.id == term_id) {
            tabs.remove(pos);
            if let Some(mut pty) = self.terms.remove(&term_id) {
                pty.kill();
            }
            if tabs.is_empty() {
                self.active_tab.remove(env_id);
            } else if self.active_tab.get(env_id).copied() == Some(term_id) {
                let next_idx = pos.min(tabs.len() - 1);
                self.active_tab.insert(env_id.to_string(), tabs[next_idx].id);
            }
        }
    }

    pub fn ensure_for_env(
        &mut self,
        env_id: &str,
        cwd: &Path,
        rows: u16,
        cols: u16,
    ) -> Result<&mut WorktreePty> {
        let active_id = match self.active_tab.get(env_id).copied() {
            Some(id) => {
                let alive = self
                    .terms
                    .get_mut(&id)
                    .map(WorktreePty::is_alive)
                    .unwrap_or(false);
                if !alive {
                    let pty = WorktreePty::spawn(cwd, rows, cols, self.dirty_tx.clone())?;
                    self.terms.insert(id, pty);
                }
                id
            }
            None => self.create_tab(env_id, cwd, rows, cols, None)?,
        };
        Ok(self.terms.get_mut(&active_id).expect("active PTY exists"))
    }

    pub fn get(&self, env_id: &str) -> Option<&WorktreePty> {
        let id = self.active_tab.get(env_id)?;
        self.terms.get(id)
    }

    pub fn get_mut(&mut self, env_id: &str) -> Option<&mut WorktreePty> {
        let id = *self.active_tab.get(env_id)?;
        self.terms.get_mut(&id)
    }

    pub fn remove_env(&mut self, env_id: &str) {
        if let Some(tabs) = self.env_tabs.remove(env_id) {
            for t in tabs {
                if let Some(mut pty) = self.terms.remove(&t.id) {
                    pty.kill();
                }
            }
        }
        self.active_tab.remove(env_id);
    }

    pub fn shutdown_all(&mut self) {
        for (_, mut pty) in self.terms.drain() {
            pty.kill();
        }
        self.env_tabs.clear();
        self.active_tab.clear();
    }
}

fn key_event_to_pty_bytes(key: KeyEvent) -> Option<Vec<u8>> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);

    let mut out = Vec::new();
    match key.code {
        KeyCode::Char(c) => {
            if ctrl {
                let lower = c.to_ascii_lowercase();
                if lower.is_ascii_lowercase() {
                    let ctrl_byte = (lower as u8) - b'a' + 1;
                    if alt {
                        out.push(0x1b);
                    }
                    out.push(ctrl_byte);
                    return Some(out);
                }
            }
            if alt {
                out.push(0x1b);
            }
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            Some(out)
        }
        KeyCode::Enter => Some(vec![b'\r']),
        KeyCode::Backspace => Some(vec![0x7f]),
        KeyCode::Tab => Some(vec![b'\t']),
        KeyCode::BackTab => Some(b"\x1b[Z".to_vec()),
        KeyCode::Esc => Some(vec![0x1b]),
        KeyCode::Up => Some(b"\x1b[A".to_vec()),
        KeyCode::Down => Some(b"\x1b[B".to_vec()),
        KeyCode::Right => Some(b"\x1b[C".to_vec()),
        KeyCode::Left => Some(b"\x1b[D".to_vec()),
        KeyCode::Home => Some(b"\x1b[H".to_vec()),
        KeyCode::End => Some(b"\x1b[F".to_vec()),
        KeyCode::PageUp => Some(b"\x1b[5~".to_vec()),
        KeyCode::PageDown => Some(b"\x1b[6~".to_vec()),
        KeyCode::Delete => Some(b"\x1b[3~".to_vec()),
        _ => None,
    }
}
