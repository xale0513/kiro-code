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
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::app::{App, CenterTab};
use crate::ui::chat::render_chat_pane;
use crate::ui::git_view::render_git_pane;
use crate::ui::inspector::render_inspector;
use crate::ui::modals::render_modal;
use crate::ui::sidebar::render_sidebar;
use crate::ui::term_view::render_term_pane;
use crate::ui::theme::{ACCENT, ERR, HAIRLINE, MUTED, TEXT_PRIMARY};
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

    match app.center_tab {
        CenterTab::Chat => render_chat_pane(f, center_area, app),
        CenterTab::Git => render_git_pane(f, center_area, app),
        CenterTab::Term => render_term_pane(f, center_area, app),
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
