use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::ui::theme::{ACCENT, ERR, MUTED, SUBTLE, TEXT_PRIMARY, WARN};

pub fn render_top_bar(f: &mut Frame, area: Rect, app: &mut App) {
    let repo_name = app
        .active_project()
        .map(|p| p.name.as_str())
        .or_else(|| app.main_repo_root.file_name().and_then(|s| s.to_str()))
        .unwrap_or("repo");

    let (running, perm, _idle, err) = app.sessions.status_counts();

    let mut spans = Vec::new();
    let mut col_x = area.x;

    let push_span = |spans: &mut Vec<Span<'static>>, col_x: &mut u16, text: String, style: Style| {
        let w = UnicodeWidthStr::width(text.as_str()) as u16;
        *col_x = col_x.saturating_add(w);
        spans.push(Span::styled(text, style));
    };

    push_span(
        &mut spans,
        &mut col_x,
        " ✻ ".to_string(),
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    );
    push_span(
        &mut spans,
        &mut col_x,
        "kiro-code".to_string(),
        Style::default()
            .fg(TEXT_PRIMARY)
            .add_modifier(Modifier::BOLD),
    );
    if !app.cli_caps.version.is_empty() {
        push_span(
            &mut spans,
            &mut col_x,
            format!(" · kiro {}", app.cli_caps.version),
            Style::default().fg(MUTED),
        );
    }
    let proj_x = col_x;
    let proj_lbl = format!("  {repo_name} ▾  ");
    let proj_w = UnicodeWidthStr::width(proj_lbl.as_str()) as u16;
    app.hit_map.top_project_btn = Some(Rect::new(proj_x, area.y, proj_w, 1));
    push_span(
        &mut spans,
        &mut col_x,
        proj_lbl,
        Style::default().fg(SUBTLE),
    );

    if running > 0 {
        push_span(
            &mut spans,
            &mut col_x,
            format!("  ✻ {running} active"),
            Style::default().fg(ACCENT),
        );
    }
    if perm > 0 {
        push_span(
            &mut spans,
            &mut col_x,
            format!("  ⚠ {perm} perm"),
            Style::default().fg(WARN).add_modifier(Modifier::BOLD),
        );
    }
    if err > 0 {
        push_span(
            &mut spans,
            &mut col_x,
            format!("  ● {err} err"),
            Style::default().fg(ERR),
        );
    }
    push_span(
        &mut spans,
        &mut col_x,
        "   │  ^G Git · ^T Term · ^] Chat · ^P Projects · ^K Worktrees · F1 Help".to_string(),
        Style::default().fg(MUTED),
    );

    f.render_widget(Paragraph::new(Line::from(spans)), area);
}
