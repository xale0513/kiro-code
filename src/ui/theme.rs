use ratatui::style::{Color, Modifier, Style};

use crate::session::state::SessionStatus;

/// Claude Code inspired warm terracotta accent + clean dark neutral palette.
pub const ACCENT: Color = Color::Rgb(217, 119, 87); // #D97757 Claude coral/orange
pub const ACCENT_ALT: Color = Color::Rgb(118, 178, 228); // Soft sky blue for code/MCP
pub const OK: Color = Color::Rgb(92, 198, 132);
pub const WARN: Color = Color::Rgb(234, 179, 78);
pub const ERR: Color = Color::Rgb(232, 102, 102);
pub const TEXT_PRIMARY: Color = Color::Rgb(236, 238, 244);
pub const SUBTLE: Color = Color::Rgb(158, 165, 179);
pub const MUTED: Color = Color::Rgb(96, 103, 118);
pub const HAIRLINE: Color = Color::Rgb(58, 64, 78);
pub const USER_BG: Color = Color::Rgb(34, 38, 48);
pub const CODE_BG: Color = Color::Rgb(24, 27, 35);
pub const BG_MODAL: Color = Color::Rgb(22, 25, 33);
pub const BG_SELECT: Color = Color::Rgb(42, 47, 60);

/// Claude Code style star/asterisk spinner frames (`✻`, `✢`, `✳`, `✶`, `✹`, `✺`).
pub const SPINNER_FRAMES: &[&str] = &["✢", "✳", "✶", "✻", "✹", "✻", "✶", "✳"];

pub fn border_style(focused: bool) -> Style {
    if focused {
        Style::default().fg(ACCENT)
    } else {
        Style::default().fg(HAIRLINE)
    }
}

pub fn title_style(focused: bool) -> Style {
    if focused {
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(SUBTLE)
    }
}

pub fn status_badge(status: SessionStatus, tick: u64) -> (&'static str, Style) {
    match status {
        SessionStatus::NotStarted => ("○", Style::default().fg(MUTED)),
        SessionStatus::Stopped => ("◌", Style::default().fg(MUTED)),
        SessionStatus::Starting => {
            let f = SPINNER_FRAMES[(tick as usize) % SPINNER_FRAMES.len()];
            (f, Style::default().fg(ACCENT))
        }
        SessionStatus::Idle => ("●", Style::default().fg(OK)),
        SessionStatus::Running => {
            let f = SPINNER_FRAMES[(tick as usize) % SPINNER_FRAMES.len()];
            (f, Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))
        }
        SessionStatus::WaitingPermission => (
            "⚠",
            Style::default().fg(WARN).add_modifier(Modifier::BOLD),
        ),
        SessionStatus::Error => ("●", Style::default().fg(ERR).add_modifier(Modifier::BOLD)),
    }
}

pub fn mini_bar(pct: f32, width: usize) -> (String, Color) {
    let clamped = pct.clamp(0.0, 100.0);
    let filled = ((clamped / 100.0) * (width as f32)).round() as usize;
    let filled = filled.min(width);
    let empty = width.saturating_sub(filled);
    let color = if clamped >= 80.0 {
        ERR
    } else if clamped >= 55.0 {
        WARN
    } else {
        OK
    };
    (format!("{}{}", "━".repeat(filled), "─".repeat(empty)), color)
}
