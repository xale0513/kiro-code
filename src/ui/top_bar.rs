use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use crate::app::{App, CenterTab};
use crate::ui::theme::{ACCENT, ERR, HAIRLINE, MUTED, OK, SUBTLE, TEXT_PRIMARY, WARN};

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

    let git_dirty = if app.center_tab == CenterTab::Git {
        app.git_view.snapshot.changed_files.len()
    } else {
        app.active_worktree()
            .map(|w| w.summary.staged + w.summary.modified + w.summary.untracked)
            .unwrap_or(0)
    };
    let git_label = if git_dirty > 0 {
        format!(" Git ({git_dirty}) ")
    } else {
        " Git ".to_string()
    };

    let tabs: [(CenterTab, String, &str); 3] = [
        (CenterTab::Chat, " Chat ".to_string(), "^] "),
        (CenterTab::Git, git_label, "^G "),
        (CenterTab::Term, " Term ".to_string(), "^T "),
    ];
    for (tab, label, key_hint) in tabs {
        let tab_x = col_x;
        let w = (UnicodeWidthStr::width(label.as_str()) + UnicodeWidthStr::width(key_hint)) as u16;
        app.hit_map
            .top_tabs
            .push((Rect::new(tab_x, area.y, w, 1), tab));
        let (lbl_style, hint_style) = if app.center_tab == tab {
            (
                Style::default()
                    .fg(Color::Black)
                    .bg(ACCENT)
                    .add_modifier(Modifier::BOLD),
                Style::default().fg(Color::Black).bg(ACCENT),
            )
        } else {
            (
                Style::default().fg(TEXT_PRIMARY).bg(HAIRLINE),
                Style::default().fg(MUTED).bg(HAIRLINE),
            )
        };
        push_span(&mut spans, &mut col_x, label, lbl_style);
        push_span(&mut spans, &mut col_x, key_hint.to_string(), hint_style);
        push_span(&mut spans, &mut col_x, " ".to_string(), Style::default());
    }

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
    if let Some(env) = app.active_env() {
        let label = if env.branch != env.name && !env.branch.is_empty() {
            format!("  · {} (⎇ {}) [{}]", env.name, env.branch, env.kind.short_badge())
        } else {
            format!("  · {} [{}]", env.name, env.kind.short_badge())
        };
        push_span(
            &mut spans,
            &mut col_x,
            label,
            Style::default().fg(OK),
        );
    }

    push_span(
        &mut spans,
        &mut col_x,
        "   │  ^\\ cycle · ^B/^I panes · Alt+M mouse · / cmds · F1 help".to_string(),
        Style::default().fg(MUTED),
    );

    f.render_widget(Paragraph::new(Line::from(spans)), area);
}
