use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, DragTarget, FocusArea, GitSubTab};
use crate::ui::theme::{
    ACCENT, ACCENT_ALT, BG_SELECT, ERR, HAIRLINE, MUTED, OK, SUBTLE, TEXT_PRIMARY, WARN,
    border_style, title_style,
};
use crate::ui::wrap::render_vertical_scrollbar;

pub fn render_git_pane(f: &mut Frame, area: Rect, app: &mut App) {
    let focused = app.focus == FocusArea::GitPane;
    let left_pct = app.git_split_pct.clamp(20, 75);

    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(left_pct),
            Constraint::Percentage(100 - left_pct),
        ])
        .split(area);

    app.hit_map.git_pane_area = Some(area);
    app.hit_map.git_split_col = Some(chunks[1].x);

    let dragging = app.drag_target == Some(DragTarget::GitSplit);
    render_git_left_list(
        f,
        chunks[0],
        app,
        (focused && !app.git_view.diff_focused) || dragging,
    );
    render_git_diff_viewer(
        f,
        chunks[1],
        app,
        (focused && app.git_view.diff_focused) || dragging,
    );
}

fn render_git_left_list(f: &mut Frame, area: Rect, app: &mut App, focused: bool) {
    let subtabs = [
        (
            GitSubTab::Changes,
            format!(" 1:Changes({}) ", app.git_view.snapshot.changed_files.len()),
        ),
        (
            GitSubTab::Branches,
            format!(" 2:Branches({}) ", app.git_view.snapshot.branches.len()),
        ),
        (
            GitSubTab::Commits,
            format!(" 3:Commits({}) ", app.git_view.snapshot.commits.len()),
        ),
    ];

    let inner_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(4)])
        .split(area);

    let mut tab_spans = Vec::new();
    let mut cx = inner_layout[0].x;
    for (st, label) in subtabs {
        let w = UnicodeWidthStr::width(label.as_str()) as u16;
        app.hit_map
            .git_subtabs
            .push((Rect::new(cx, inner_layout[0].y, w, 1), st));
        cx = cx.saturating_add(w + 1);

        if app.git_view.sub_tab == st {
            tab_spans.push(Span::styled(
                label,
                Style::default()
                    .fg(Color::Black)
                    .bg(ACCENT)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            tab_spans.push(Span::styled(
                label,
                Style::default().fg(SUBTLE).bg(HAIRLINE),
            ));
        }
        tab_spans.push(Span::raw(" "));
    }
    f.render_widget(Paragraph::new(Line::from(tab_spans)), inner_layout[0]);

    let mut items = Vec::new();
    let len;
    match app.git_view.sub_tab {
        GitSubTab::Changes => {
            len = app.git_view.snapshot.changed_files.len();
            if len == 0 {
                items.push(ListItem::new(Line::from(Span::styled(
                    "  Working tree clean ✓",
                    Style::default().fg(OK),
                ))));
            }
            for cf in &app.git_view.snapshot.changed_files {
                let (tag, col) = if cf.is_untracked {
                    (" ? ", WARN)
                } else if cf.staged {
                    (" S ", OK)
                } else {
                    (" M ", ACCENT_ALT)
                };
                items.push(ListItem::new(Line::from(vec![
                    Span::styled(tag, Style::default().fg(col).add_modifier(Modifier::BOLD)),
                    Span::styled(format!("{} ", cf.code), Style::default().fg(MUTED)),
                    Span::styled(cf.path.clone(), Style::default().fg(TEXT_PRIMARY)),
                ])));
            }
        }
        GitSubTab::Branches => {
            len = app.git_view.snapshot.branches.len();
            for b in &app.git_view.snapshot.branches {
                let prefix = if b.is_current { "❯ " } else { "  " };
                let col = if b.is_current {
                    OK
                } else if b.is_remote {
                    MUTED
                } else {
                    TEXT_PRIMARY
                };
                let mut spans = vec![
                    Span::styled(prefix, Style::default().fg(OK)),
                    Span::styled(b.name.clone(), Style::default().fg(col)),
                ];
                if let Some(up) = &b.upstream {
                    spans.push(Span::styled(
                        format!(" → {up}"),
                        Style::default().fg(MUTED),
                    ));
                }
                if b.worktree_path.is_some() && !b.is_current {
                    spans.push(Span::styled(" [wt]", Style::default().fg(ACCENT)));
                }
                items.push(ListItem::new(vec![
                    Line::from(spans),
                    Line::from(Span::styled(
                        format!("    {}", b.subject),
                        Style::default().fg(MUTED),
                    )),
                ]));
            }
        }
        GitSubTab::Commits => {
            len = app.git_view.snapshot.commits.len();
            for c in &app.git_view.snapshot.commits {
                items.push(ListItem::new(vec![
                    Line::from(vec![
                        Span::styled(
                            format!("{} ", c.short_sha),
                            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(c.subject.clone(), Style::default().fg(TEXT_PRIMARY)),
                    ]),
                    Line::from(Span::styled(
                        format!("  {} · {}", c.author, c.rel_time),
                        Style::default().fg(MUTED),
                    )),
                ]));
            }
        }
    }

    let hint = match app.git_view.sub_tab {
        GitSubTab::Changes => " Files [s:stage S:all m:commit B:base r:refresh · i:chat t:term] ",
        GitSubTab::Branches => " Branches [Enter:checkout w:new wt · i:chat t:term] ",
        GitSubTab::Commits => " Commits [j/k:diff · i:chat t:term] ",
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style(focused))
        .title(Span::styled(hint, title_style(focused)));
    app.hit_map.git_list = Some(block.inner(inner_layout[1]));

    let list = List::new(items)
        .block(block)
        .highlight_style(Style::default().bg(BG_SELECT));

    let mut state = ListState::default();
    if len > 0 {
        state.select(Some(app.git_view.cursor.min(len - 1)));
    }
    f.render_stateful_widget(list, inner_layout[1], &mut state);
}

fn render_git_diff_viewer(f: &mut Frame, area: Rect, app: &mut App, focused: bool) {
    let title = if app.git_view.diff_title.is_empty() {
        " Diff [Wheel or j/k scroll] ".to_string()
    } else {
        format!(" Diff: {} ", app.git_view.diff_title)
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style(focused))
        .title(Span::styled(title, title_style(focused)));
    let inner = block.inner(area);
    app.hit_map.git_diff = Some(area);
    f.render_widget(block, area);

    let all_lines: Vec<&str> = app.git_view.current_diff.lines().collect();
    let total = all_lines.len().max(1);
    let vh = inner.height as usize;
    let max_scroll = total.saturating_sub(vh);
    app.git_view.diff_max_scroll = max_scroll;
    app.git_view.diff_scroll = app.git_view.diff_scroll.min(max_scroll);

    let start = app.git_view.diff_scroll;
    let end = (start + vh).min(all_lines.len());
    let visible: Vec<Line> = all_lines[start..end]
        .iter()
        .map(|l| {
            let style = if l.starts_with("+++") || l.starts_with("---") {
                Style::default()
                    .fg(TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD)
            } else if l.starts_with('+') {
                Style::default().fg(OK)
            } else if l.starts_with('-') {
                Style::default().fg(ERR)
            } else if l.starts_with("@@") {
                Style::default().fg(ACCENT_ALT)
            } else if l.starts_with("commit ") {
                Style::default().fg(WARN).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(SUBTLE)
            };
            Line::from(Span::styled((*l).to_string(), style))
        })
        .collect();

    f.render_widget(Paragraph::new(visible), inner);
    render_vertical_scrollbar(f, inner, total, vh, start, focused);
}
