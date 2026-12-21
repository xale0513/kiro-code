pub mod chat;
pub mod git_view;
pub mod inspector;
pub mod modals;
pub mod sidebar;
pub mod term_view;
pub mod theme;
pub mod top_bar;
pub mod wrap;

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, CenterTab, ContextMenuState};
use crate::ui::chat::render_chat_pane;
use crate::ui::git_view::render_git_pane;
use crate::ui::inspector::render_inspector;
use crate::ui::modals::render_modal;
use crate::ui::sidebar::render_sidebar;
use crate::ui::term_view::render_term_pane;
use crate::ui::theme::{
    ACCENT, BG_MODAL, BG_SELECT, ERR, HAIRLINE, MUTED, OK, TEXT_PRIMARY,
};
use crate::ui::top_bar::render_top_bar;

pub fn render_app(f: &mut Frame, app: &mut App) {
    app.hit_map.clear();
    let size = f.area();
    let has_toast = app.active_toast().is_some();

    let root_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(8),
            Constraint::Length(if has_toast { 1 } else { 0 }),
        ])
        .split(size);

    render_top_bar(f, root_chunks[0], app);

    let top_rule = "─".repeat(size.width as usize);
    f.render_widget(
        Paragraph::new(Span::styled(top_rule, Style::default().fg(HAIRLINE))),
        root_chunks[1],
    );

    let show_left = app.show_sidebar && size.width >= 72;
    let show_right = app.show_inspector && size.width >= 88;

    let max_side_budget = size.width.saturating_sub(36);
    let left_w = if show_left {
        app.sidebar_width.clamp(18, max_side_budget.min(80))
    } else {
        0
    };
    let rem_after_left = max_side_budget.saturating_sub(left_w);
    let right_w = if show_right && rem_after_left >= 24 {
        app.inspector_width.clamp(26, rem_after_left.min(84))
    } else {
        0
    };

    let mut h_constraints = Vec::new();
    if left_w > 0 {
        h_constraints.push(Constraint::Length(left_w));
    }
    h_constraints.push(Constraint::Min(32));
    if right_w > 0 {
        h_constraints.push(Constraint::Length(right_w));
    }

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints(h_constraints)
        .split(root_chunks[2]);

    let mut col_idx = 0;
    if left_w > 0 {
        let left_area = cols[col_idx];
        app.hit_map.sidebar_resize_col = Some(left_area.x + left_area.width.saturating_sub(1));
        render_sidebar(f, left_area, app);
        col_idx += 1;
    }

    let center_area = cols[col_idx];
    col_idx += 1;

    let center_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(4)])
        .split(center_area);
    render_center_mode_bar(f, center_chunks[0], app);

    match app.center_tab {
        CenterTab::Chat => render_chat_pane(f, center_chunks[1], app),
        CenterTab::Git => render_git_pane(f, center_chunks[1], app),
        CenterTab::Term => render_term_pane(f, center_chunks[1], app),
    }

    if right_w > 0 {
        let right_area = cols[col_idx];
        app.hit_map.inspector_resize_col = Some(right_area.x);
        render_inspector(f, right_area, app);
    }

    if let Some((msg, is_err)) = app.active_toast() {
        let col = if is_err { ERR } else { ACCENT };
        let line = Line::from(vec![
            Span::styled(
                if is_err { "  ● " } else { "  ✻ " },
                Style::default().fg(col).add_modifier(Modifier::BOLD),
            ),
            Span::styled(msg.to_string(), Style::default().fg(TEXT_PRIMARY)),
            Span::styled("  (Esc)", Style::default().fg(MUTED)),
        ]);
        f.render_widget(Paragraph::new(line), root_chunks[3]);
    }

    if let Some(modal) = app.modal.clone() {
        render_modal(f, size, app, &modal);
    }

    if let Some(menu) = app.context_menu.clone() {
        render_context_menu(f, size, app, &menu);
    }

    if let Some(sel) = app.selection {
        let buf = f.buffer_mut();
        let buf_area = buf.area;
        let ((sc, sr), (ec, er)) = sel.ordered();
        let b = sel.bounds.intersection(buf_area);

        if app.pending_copy_selection && b.width > 0 && b.height > 0 {
            let start_y = sr.clamp(b.y, b.y + b.height - 1);
            let end_y = er.clamp(b.y, b.y + b.height - 1);
            let mut lines = Vec::with_capacity((end_y - start_y + 1) as usize);
            for y in start_y..=end_y {
                let x0 = if y == sr {
                    sc.clamp(b.x, b.x + b.width - 1)
                } else {
                    b.x
                };
                let x1 = if y == er {
                    ec.clamp(b.x, b.x + b.width - 1)
                } else {
                    b.x + b.width - 1
                };
                let mut line = String::new();
                for x in x0..=x1 {
                    let cell = &buf[(x, y)];
                    if !cell.skip && !cell.symbol().is_empty() {
                        line.push_str(cell.symbol());
                    }
                }
                lines.push(line.trim_end().to_string());
            }
            let text = lines.join("\n").trim_end_matches('\n').to_string();
            if !text.is_empty() {
                app.pending_copy_text = Some(text);
            }
            app.pending_copy_selection = false;
        }

        if sel.is_non_empty() {
            for y in b.y..b.y.saturating_add(b.height) {
                for x in b.x..b.x.saturating_add(b.width) {
                    if sel.contains(x, y) {
                        let cell = &mut buf[(x, y)];
                        cell.set_style(cell.style().add_modifier(Modifier::REVERSED));
                    }
                }
            }
        }
    }
}

fn render_center_mode_bar(f: &mut Frame, area: Rect, app: &mut App) {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut col_x = area.x;

    let push_span = |spans: &mut Vec<Span<'static>>, col_x: &mut u16, text: String, style: Style| {
        let w = UnicodeWidthStr::width(text.as_str()) as u16;
        *col_x = col_x.saturating_add(w);
        spans.push(Span::styled(text, style));
    };

    push_span(&mut spans, &mut col_x, " ".to_string(), Style::default());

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

    if let Some(proj) = app.active_project()
        && let Some(env) = app.active_env()
    {
        let scope = if env.branch != env.name && !env.branch.is_empty() {
            format!(
                " │  {} / {} (⎇ {}) [{}]",
                proj.name,
                env.name,
                env.branch,
                env.kind.short_badge()
            )
        } else {
            format!(
                " │  {} / {} [{}]",
                proj.name,
                env.name,
                env.kind.short_badge()
            )
        };
        push_span(&mut spans, &mut col_x, scope, Style::default().fg(OK));
    }

    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_context_menu(f: &mut Frame, area: Rect, app: &mut App, menu: &ContextMenuState) {
    if menu.items.is_empty() || area.width < 16 || area.height < 5 {
        return;
    }
    let max_label = menu
        .items
        .iter()
        .map(|i| UnicodeWidthStr::width(i.label.as_str()))
        .max()
        .unwrap_or(10);
    let title_w = UnicodeWidthStr::width(menu.title.as_str()) + 4;
    let w = (max_label + 6)
        .max(title_w)
        .clamp(20, area.width.saturating_sub(2) as usize) as u16;
    let h = (menu.items.len() as u16 + 2).min(area.height.saturating_sub(2));
    let x = menu.x.min(area.x + area.width.saturating_sub(w));
    let y = menu.y.min(area.y + area.height.saturating_sub(h));
    let rect = Rect::new(x, y, w, h);

    app.hit_map.context_menu = Some(rect);
    app.hit_map.context_menu_items.clear();

    f.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .style(Style::default().bg(BG_MODAL))
        .border_style(Style::default().fg(ACCENT))
        .title(Span::styled(
            format!(" {} ", menu.title),
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(rect);
    f.render_widget(block, rect);

    for (idx, item) in menu.items.iter().enumerate() {
        if idx as u16 >= inner.height {
            break;
        }
        let row_rect = Rect::new(inner.x, inner.y + idx as u16, inner.width, 1);
        app.hit_map.context_menu_items.push((row_rect, idx));

        let is_sel = idx == menu.cursor;
        let bg = if is_sel { BG_SELECT } else { BG_MODAL };
        let fg = if item.danger { ERR } else { TEXT_PRIMARY };
        let marker = if is_sel { " ▸ " } else { "   " };
        let line = Line::from(vec![
            Span::styled(marker, Style::default().fg(ACCENT).bg(bg)),
            Span::styled(
                item.label.clone(),
                Style::default()
                    .fg(fg)
                    .bg(bg)
                    .add_modifier(if is_sel {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            ),
        ]);
        f.render_widget(Paragraph::new(line).style(Style::default().bg(bg)), row_rect);
    }
}
