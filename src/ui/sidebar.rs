use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph};

use crate::app::{App, DragTarget, FocusArea, SidebarRow};
use crate::session::state::SessionStatus;
use crate::ui::theme::{
    ACCENT, ACCENT_ALT, BG_SELECT, HAIRLINE, MUTED, OK, SUBTLE, TEXT_PRIMARY, WARN, status_badge,
    title_style,
};
use crate::workspace::EnvKind;

pub fn render_sidebar(f: &mut Frame, area: Rect, app: &mut App) {
    let focused = app.focus == FocusArea::Sidebar;
    let dragging = app.drag_target == Some(DragTarget::LeftSidebar);
    let hovered = app.hover_resize == Some(DragTarget::LeftSidebar);
    app.hit_map.sidebar = Some(area);

    let block = Block::default()
        .borders(Borders::RIGHT)
        .border_type(if dragging || hovered {
            BorderType::Thick
        } else {
            BorderType::Plain
        })
        .border_style(Style::default().fg(if dragging || hovered || focused {
            ACCENT
        } else {
            HAIRLINE
        }))
        .title(Span::styled(
            format!(" Projects ({}) ⇔ ", app.manifest.projects.len()),
            title_style(focused || dragging || hovered),
        ));

    let inner = block.inner(area);
    f.render_widget(block, area);

    // Subtle drag-grip handle in the middle of the right border so resizing is discoverable.
    if area.height >= 5 && area.width >= 2 {
        let bx = area.x + area.width - 1;
        let mid_y = area.y + area.height / 2;
        let grip_col = if dragging || hovered { ACCENT } else { MUTED };
        for dy in [-1i16, 0, 1] {
            let gy = (mid_y as i16 + dy) as u16;
            if gy > area.y && gy + 1 < area.y + area.height {
                let cell = &mut f.buffer_mut()[(bx, gy)];
                cell.set_symbol(if dragging || hovered { "┃" } else { "⋮" });
                cell.set_style(Style::default().fg(grip_col));
            }
        }
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(3), Constraint::Length(1)])
        .split(inner);

    // Inline clickable search bar for filtering worktrees/environments & projects
    let search_area = chunks[0];
    let has_filter = !app.sidebar_filter.is_empty();
    let clear_w = if has_filter { 3 } else { 0 };
    let search_box = Rect::new(
        search_area.x,
        search_area.y,
        search_area.width.saturating_sub(clear_w),
        1,
    );
    app.hit_map.sidebar_search_box = Some(search_box);
    if has_filter {
        let clear_rect = Rect::new(search_box.x + search_box.width, search_area.y, clear_w, 1);
        app.hit_map.sidebar_search_clear_btn = Some(clear_rect);
        f.render_widget(
            Paragraph::new(Span::styled(" × ", Style::default().fg(MUTED))),
            clear_rect,
        );
    }
    let search_bg = if app.sidebar_filter_active {
        Style::default().bg(BG_SELECT)
    } else {
        Style::default()
    };
    let search_max = search_box.width.saturating_sub(4) as usize;
    let search_line = if app.sidebar_filter_active {
        Line::from(vec![
            Span::styled(" / ", search_bg.fg(ACCENT).add_modifier(Modifier::BOLD)),
            Span::styled(
                format!("{}_", truncate_str(&app.sidebar_filter, search_max)),
                search_bg.fg(TEXT_PRIMARY),
            ),
        ])
    } else if has_filter {
        Line::from(vec![
            Span::styled(" / ", Style::default().fg(ACCENT)),
            Span::styled(
                truncate_str(&app.sidebar_filter, search_max),
                Style::default().fg(TEXT_PRIMARY),
            ),
        ])
    } else {
        Line::from(Span::styled(
            " / Search worktrees…",
            Style::default().fg(MUTED),
        ))
    };
    f.render_widget(Paragraph::new(search_line).style(search_bg), search_box);

    let list_area = chunks[1];
    app.hit_map.sidebar_list = Some(list_area);
    app.hit_map.sidebar_rows.clear();

    let rows = app.sidebar_rows();
    let inner_width = list_area.width.saturating_sub(1) as usize;
    let mut items = Vec::with_capacity(rows.len());
    let mut cur_y = list_area.y;

    let active_proj_id = app.active_project_id.clone();
    let active_env_id = app.active_env_id.clone();

    for row in &rows {
        match *row {
            SidebarRow::ProjectHeader { project_idx } => {
                let p = &app.manifest.projects[project_idx];
                let is_act_proj = active_proj_id.as_deref() == Some(p.id.as_str());
                let arrow = if p.collapsed { "▸" } else { "▾" };
                let count_suffix = if p.collapsed {
                    format!(" ({})", p.environments.len())
                } else {
                    String::new()
                };
                let max_name = inner_width.saturating_sub(9).max(6);
                let label = truncate_str(&p.name, max_name);
                let line = Line::from(vec![
                    Span::styled(
                        format!(" {arrow} "),
                        Style::default().fg(if is_act_proj { ACCENT } else { SUBTLE }),
                    ),
                    Span::styled(
                        label,
                        Style::default()
                            .fg(if is_act_proj { TEXT_PRIMARY } else { SUBTLE })
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(count_suffix, Style::default().fg(MUTED)),
                    Span::styled("  +", Style::default().fg(ACCENT)),
                ]);
                if cur_y < list_area.y + list_area.height {
                    app.hit_map.sidebar_rows.push((
                        Rect::new(list_area.x, cur_y, list_area.width, 1),
                        SidebarRow::ProjectHeader { project_idx },
                    ));
                }
                cur_y = cur_y.saturating_add(1);
                items.push(ListItem::new(line));
            }
            SidebarRow::EnvItem {
                project_idx,
                env_idx,
            } => {
                let env = &app.manifest.projects[project_idx].environments[env_idx];
                let is_active = active_env_id.as_deref() == Some(env.id.as_str());
                let st_opt = app.sessions.get_state(&env.id);
                let status = app.sessions.env_aggregate_status(&env.id);
                let (icon, icon_style) = status_badge(status, app.tick_count);
                let unread = app.sessions.env_has_unread(&env.id);
                let chat_cnt = app
                    .sessions
                    .tabs_for_env(&env.id)
                    .len()
                    .max(env.chats.len());
                let term_cnt = app
                    .ptys
                    .tabs_for_env(&env.id)
                    .len()
                    .max(env.terms.len());

                let kind_col = match env.kind {
                    EnvKind::Worktree => ACCENT_ALT,
                    EnvKind::Branch => OK,
                };
                let mut suffix_w = 5usize; // ` [wt]`
                if chat_cnt > 1 {
                    suffix_w += 3;
                }
                if term_cnt > 0 {
                    suffix_w += 3;
                }
                let max_name = inner_width.saturating_sub(6 + suffix_w).max(8);

                let mut line1 = vec![
                    Span::styled(
                        if is_active { "  ❯ " } else { "    " },
                        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(format!("{icon} "), icon_style),
                    Span::styled(
                        truncate_str(&env.name, max_name),
                        if is_active {
                            Style::default()
                                .fg(TEXT_PRIMARY)
                                .add_modifier(Modifier::BOLD)
                        } else if unread {
                            Style::default().fg(WARN).add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(SUBTLE)
                        },
                    ),
                    Span::styled(
                        format!(" [{}]", env.kind.short_badge()),
                        Style::default().fg(kind_col),
                    ),
                ];
                if chat_cnt > 1 {
                    line1.push(Span::styled(
                        format!(" ×{chat_cnt}"),
                        Style::default().fg(ACCENT),
                    ));
                }
                if term_cnt > 0 {
                    line1.push(Span::styled(
                        format!(" ${term_cnt}"),
                        Style::default().fg(ACCENT_ALT),
                    ));
                }

                let mut meta = vec![Span::raw("      ")];
                if env.branch != env.name {
                    let max_branch = inner_width.saturating_sub(16).max(12);
                    meta.push(Span::styled(
                        format!("⎇ {} ", truncate_str(&env.branch, max_branch)),
                        Style::default().fg(MUTED),
                    ));
                }
                if let Some(st) = st_opt
                    && st.status != SessionStatus::NotStarted
                {
                    let live_cr = app.sessions.env_total_credits(&env.id);
                    meta.push(Span::styled(
                        truncate_str(&st.current_agent, 10),
                        Style::default().fg(MUTED),
                    ));
                    if live_cr > 0.0 {
                        meta.push(Span::styled(
                            format!(" · {live_cr:.2}cr"),
                            Style::default().fg(SUBTLE),
                        ));
                    }
                } else {
                    let hist_cr = app.telemetry.worktree_historical_credits(&env.path);
                    if hist_cr > 0.0 {
                        meta.push(Span::styled(
                            format!("{hist_cr:.2}cr"),
                            Style::default().fg(MUTED),
                        ));
                    } else if env.stash_label.is_some() {
                        meta.push(Span::styled("stashed", Style::default().fg(WARN)));
                    } else {
                        meta.push(Span::styled("saved", Style::default().fg(MUTED)));
                    }
                }

                if cur_y < list_area.y + list_area.height {
                    let h = 2.min((list_area.y + list_area.height).saturating_sub(cur_y));
                    app.hit_map.sidebar_rows.push((
                        Rect::new(list_area.x, cur_y, list_area.width, h),
                        SidebarRow::EnvItem {
                            project_idx,
                            env_idx,
                        },
                    ));
                }
                cur_y = cur_y.saturating_add(2);
                items.push(ListItem::new(vec![Line::from(line1), Line::from(meta)]));
            }
        }
    }

    let list = List::new(items).highlight_style(if focused {
        Style::default().bg(BG_SELECT)
    } else {
        Style::default()
    });
    let mut state = ListState::default();
    if !rows.is_empty() {
        state.select(Some(app.sidebar_cursor.min(rows.len() - 1)));
    }
    if rows.is_empty() && !app.sidebar_filter.trim().is_empty() {
        f.render_widget(
            Paragraph::new(Span::styled("  No matching worktrees", Style::default().fg(MUTED))),
            list_area,
        );
    } else {
        f.render_stateful_widget(list, list_area, &mut state);
    }

    // Bottom footer: clickable `+ Project` and `+ Env`
    let footer_area = chunks[2];
    let half = footer_area.width / 2;
    let add_proj_rect = Rect::new(footer_area.x, footer_area.y, half, 1);
    let add_env_rect = Rect::new(footer_area.x + half, footer_area.y, footer_area.width - half, 1);
    app.hit_map.sidebar_add_project_btn = Some(add_proj_rect);
    app.hit_map.sidebar_add_env_btn = Some(add_env_rect);

    f.render_widget(
        Paragraph::new(Span::styled(
            " + Project",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )),
        add_proj_rect,
    );
    f.render_widget(
        Paragraph::new(Span::styled(
            "+ Env",
            Style::default().fg(OK).add_modifier(Modifier::BOLD),
        )),
        add_env_rect,
    );
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}
