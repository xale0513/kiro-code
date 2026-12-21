use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::acp::ToolStatus;
use crate::app::{App, FocusArea};
use crate::session::state::{ChatItem, SessionStatus};
use crate::ui::theme::{
    ACCENT, ACCENT_ALT, BG_MODAL, BG_SELECT, CODE_BG, ERR, HAIRLINE, MUTED, OK, SPINNER_FRAMES,
    SUBTLE, TEXT_PRIMARY, USER_BG, WARN, mini_bar, status_badge,
};
use crate::ui::wrap::{render_vertical_scrollbar, wrap_styled_lines};
use crate::worktree::diff::render_inline_file_diff;

pub fn render_chat_pane(f: &mut Frame, area: Rect, app: &mut App) {
    let env_id = app.active_env_id.clone();
    let env_path = app.active_env_path();
    let has_perm = env_id
        .as_deref()
        .and_then(|id| app.sessions.get_state(id))
        .map(|s| !s.pending_permissions.is_empty())
        .unwrap_or(false);

    let input_lines = app.input.lines().len().clamp(1, 6) as u16;
    let input_section_h = input_lines + 3;
    let perm_h = if has_perm { 6 } else { 0 };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(perm_h),
            Constraint::Length(input_section_h),
        ])
        .split(area);

    render_chat_tabs_bar(f, chunks[0], app, env_id.as_deref());
    app.hit_map.chat_transcript = Some(chunks[1]);
    render_transcript(f, chunks[1], app, env_id.as_deref(), env_path.as_deref());
    if has_perm {
        render_permission_card(f, chunks[2], app, env_id.as_deref());
    }
    render_claude_prompt_and_status(f, chunks[3], app);

    if app.focus == FocusArea::Input && !has_perm {
        let suggestions = app.current_slash_suggestions();
        if !suggestions.is_empty() {
            let total = suggestions.len();
            let visible_rows = total.min(10);
            let popup_h = (visible_rows as u16) + 2;
            let popup_w = chunks[3].width.saturating_sub(4).min(80);
            let popup_y = chunks[3].y.saturating_sub(popup_h);
            let popup_rect = Rect::new(chunks[3].x + 1, popup_y, popup_w, popup_h);
            app.hit_map.slash_popup = Some(popup_rect);
            f.render_widget(Clear, popup_rect);

            let sel = app.slash_selected_idx.min(total.saturating_sub(1));
            let offset = if sel >= visible_rows {
                sel + 1 - visible_rows
            } else {
                0
            };

            let lines: Vec<Line> = suggestions
                .iter()
                .enumerate()
                .skip(offset)
                .take(visible_rows)
                .map(|(i, s)| {
                    let is_sel = i == sel;
                    let base = if is_sel {
                        Style::default().bg(BG_SELECT)
                    } else {
                        Style::default().bg(BG_MODAL)
                    };
                    let mut row_spans = vec![
                        Span::styled(
                            if is_sel { " ❯ " } else { "   " },
                            base.fg(ACCENT).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!("{:<18}", s.cmd),
                            base.fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
                        ),
                    ];
                    if !s.badge.is_empty() {
                        row_spans.push(Span::styled(
                            format!("[{}] ", s.badge),
                            base.fg(ACCENT),
                        ));
                    }
                    row_spans.push(Span::styled(s.desc.clone(), base.fg(SUBTLE)));
                    Line::from(row_spans)
                })
                .collect();

            let ver_tag = if app.cli_caps.version.is_empty() {
                String::new()
            } else {
                format!(" · kiro-cli {}", app.cli_caps.version)
            };
            let title = format!(
                " Commands ({}/{}{ver_tag} · ↑/↓/Wheel · Enter run · Tab) ",
                sel + 1,
                total
            );
            let block = Block::default()
                .borders(Borders::ALL)
                .style(Style::default().bg(BG_MODAL))
                .border_style(Style::default().fg(HAIRLINE))
                .title(Span::styled(title, Style::default().fg(SUBTLE)));
            let inner_pop = block.inner(popup_rect);
            f.render_widget(Paragraph::new(lines).block(block), popup_rect);
            render_vertical_scrollbar(f, inner_pop, total, visible_rows, offset, true);
        } else {
            // `@file` workspace fuzzy-mention popup (like kiro-cli & Claude Code!)
            let file_matches = app.current_at_file_suggestions();
            if !file_matches.is_empty() {
                let max_items = file_matches.len().min(8);
                let popup_h = (max_items as u16) + 2;
                let popup_w = chunks[2].width.saturating_sub(4).min(72);
                let popup_y = chunks[2].y.saturating_sub(popup_h);
                let popup_rect = Rect::new(chunks[2].x + 1, popup_y, popup_w, popup_h);
                app.hit_map.slash_popup = Some(popup_rect);
                f.render_widget(Clear, popup_rect);

                let sel = app.slash_selected_idx.min(max_items - 1);
                let lines: Vec<Line> = file_matches
                    .into_iter()
                    .take(max_items)
                    .enumerate()
                    .map(|(i, path)| {
                        let is_sel = i == sel;
                        let base = if is_sel {
                            Style::default().bg(BG_SELECT)
                        } else {
                            Style::default().bg(BG_MODAL)
                        };
                        Line::from(vec![
                            Span::styled(
                                if is_sel { " ❯ @" } else { "   @" },
                                base.fg(ACCENT).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(path, base.fg(TEXT_PRIMARY)),
                        ])
                    })
                    .collect();

                let popup = Paragraph::new(lines).block(
                    Block::default()
                        .borders(Borders::ALL)
                        .style(Style::default().bg(BG_MODAL))
                        .border_style(Style::default().fg(HAIRLINE))
                        .title(Span::styled(
                            " @File Context (↑/↓/Click · Tab/Enter insert) ",
                            Style::default().fg(SUBTLE),
                        )),
                );
                f.render_widget(popup, popup_rect);
            }
        }
    }
}

fn render_chat_tabs_bar(
    f: &mut Frame,
    area: Rect,
    app: &mut App,
    env_id: Option<&str>,
) {
    let Some(eid) = env_id else {
        return;
    };
    let tabs = app.sessions.tabs_for_env(eid).to_vec();
    let active_id = app.sessions.active_tab_id(eid);
    let mut spans = vec![Span::raw(" ")];
    let mut cx = area.x + 1;

    for t in &tabs {
        let is_act = Some(t.id) == active_id;
        let st = app
            .sessions
            .get_state_by_id(t.id)
            .map(|s| s.status)
            .unwrap_or(SessionStatus::NotStarted);
        let (ic, _) = status_badge(st, app.tick_count);
        let label = format!(" {ic} {} ", t.title);
        let w = UnicodeWidthStr::width(label.as_str()) as u16;
        app.hit_map
            .chat_tabs
            .push((Rect::new(cx, area.y, w, 1), t.id));
        cx = cx.saturating_add(w);

        let style = if is_act {
            Style::default()
                .fg(TEXT_PRIMARY)
                .bg(BG_SELECT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(MUTED)
        };
        spans.push(Span::styled(label, style));

        if tabs.len() > 1 {
            let close_lbl = "× ";
            let cw = UnicodeWidthStr::width(close_lbl) as u16;
            app.hit_map
                .chat_close_btns
                .push((Rect::new(cx, area.y, cw, 1), t.id));
            cx = cx.saturating_add(cw);
            spans.push(Span::styled(close_lbl, Style::default().fg(MUTED)));
        }
        spans.push(Span::raw(" "));
        cx = cx.saturating_add(1);
    }

    let new_lbl = " + New Chat ";
    let nw = UnicodeWidthStr::width(new_lbl) as u16;
    app.hit_map.chat_new_btn = Some(Rect::new(cx, area.y, nw, 1));
    spans.push(Span::styled(
        new_lbl,
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    ));

    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_transcript(
    f: &mut Frame,
    area: Rect,
    app: &mut App,
    env_id: Option<&str>,
    wt_path: Option<&std::path::Path>,
) {
    if area.width < 10 || area.height < 3 {
        return;
    }
    let chat_focused = app.focus == FocusArea::ChatStream;
    let text_area = Rect::new(
        area.x + 1,
        area.y,
        area.width.saturating_sub(3),
        area.height,
    );

    let (Some(eid), Some(path)) = (env_id, wt_path) else {
        return;
    };

    let branch_label = app
        .active_env()
        .map(|e| format!("{} · {}", e.name, e.branch))
        .unwrap_or_else(|| "main".to_string());
    let mcp_connected = app
        .merged_mcp_rows()
        .iter()
        .filter(|r| r.status == "connected")
        .count();
    let mcp_total = app.merged_mcp_rows().len();
    let skills_count = app.skills_inspector_entries().len();
    let tick = app.tick_count;

    let Some(st) = app.sessions.get_state_mut(eid) else {
        return;
    };

    let mut lines: Vec<Line<'static>> = Vec::with_capacity(st.messages.len() * 6 + 12);

    if st.messages.is_empty() {
        lines.push(Line::from(""));
        let conn_text = match st.status {
            SessionStatus::Starting => {
                let sp = SPINNER_FRAMES[(tick as usize) % SPINNER_FRAMES.len()];
                format!(" {sp} Connecting to kiro-cli acp ({})…", st.engine.as_cli_str())
            }
            SessionStatus::Idle => {
                format!(" ✻ Ready · kiro-cli acp ({})", st.engine.as_cli_str())
            }
            SessionStatus::Error => " ● Connection error — press Ctrl+R to retry".to_string(),
            _ => " ○ Ready to start".to_string(),
        };
        lines.push(Line::from(vec![
            Span::styled("╭─── ", Style::default().fg(ACCENT)),
            Span::styled(
                "kiro-code",
                Style::default()
                    .fg(TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                " ───────────────────────────────────────────────╮",
                Style::default().fg(ACCENT),
            ),
        ]));
        lines.push(Line::from(vec![
            Span::styled("│", Style::default().fg(ACCENT)),
            Span::styled(conn_text, Style::default().fg(TEXT_PRIMARY)),
        ]));
        lines.push(Line::from(vec![
            Span::styled("│ ", Style::default().fg(ACCENT)),
            Span::styled(
                format!("  cwd:   {}  (⎇ {branch_label})", path.display()),
                Style::default().fg(SUBTLE),
            ),
        ]));
        lines.push(Line::from(vec![
            Span::styled("│ ", Style::default().fg(ACCENT)),
            Span::styled(
                format!(
                    "  agent: {} · model: {} · mcp: {mcp_connected}/{mcp_total} · skills: {skills_count}",
                    st.current_agent, st.current_model
                ),
                Style::default().fg(MUTED),
            ),
        ]));
        lines.push(Line::from(Span::styled("│", Style::default().fg(ACCENT))));
        lines.push(Line::from(vec![
            Span::styled("│ ", Style::default().fg(ACCENT)),
            Span::styled("  /wt <name>", Style::default().fg(ACCENT_ALT)),
            Span::styled(" new worktree    ", Style::default().fg(MUTED)),
            Span::styled("/agent", Style::default().fg(ACCENT_ALT)),
            Span::styled(" switch agent    ", Style::default().fg(ACCENT_ALT)),
            Span::styled("/model", Style::default().fg(ACCENT_ALT)),
            Span::styled(" switch model", Style::default().fg(MUTED)),
        ]));
        lines.push(Line::from(vec![
            Span::styled("│ ", Style::default().fg(ACCENT)),
            Span::styled("  /mcp      ", Style::default().fg(ACCENT_ALT)),
            Span::styled(" MCP servers     ", Style::default().fg(MUTED)),
            Span::styled("/git  ", Style::default().fg(ACCENT_ALT)),
            Span::styled(" diff & commits  ", Style::default().fg(MUTED)),
            Span::styled("/term ", Style::default().fg(ACCENT_ALT)),
            Span::styled(" PTY shell", Style::default().fg(MUTED)),
        ]));
        lines.push(Line::from(Span::styled(
            "╰─────────────────────────────────────────────────────────────╯",
            Style::default().fg(ACCENT),
        )));
        lines.push(Line::from(""));
    }

    if !st.plan_steps.is_empty() {
        lines.push(Line::from(vec![
            Span::styled("● ", Style::default().fg(ACCENT_ALT)),
            Span::styled(
                "Plan",
                Style::default()
                    .fg(TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            ),
        ]));
        for step in &st.plan_steps {
            let (ic, col) = match step.status.as_str() {
                "completed" | "done" => ("✓", OK),
                "in_progress" => ("✻", ACCENT),
                _ => ("○", MUTED),
            };
            lines.push(Line::from(vec![
                Span::styled("  ⎿  ", Style::default().fg(HAIRLINE)),
                Span::styled(format!("{ic} "), Style::default().fg(col)),
                Span::styled(step.content.clone(), Style::default().fg(SUBTLE)),
            ]));
        }
        lines.push(Line::from(""));
    }

    let verbose_all = st.verbose_expanded;

    for item in &st.messages {
        match item {
            ChatItem::User { text, ts } => {
                for (idx, l) in text.lines().enumerate() {
                    let prefix = if idx == 0 { "❯ " } else { "  " };
                    let mut row = vec![
                        Span::styled(
                            prefix,
                            Style::default()
                                .fg(ACCENT)
                                .bg(USER_BG)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!("{l} "),
                            Style::default().fg(TEXT_PRIMARY).bg(USER_BG),
                        ),
                    ];
                    if idx == 0 && verbose_all {
                        row.push(Span::styled(
                            format!("  {}", ts.format("%H:%M:%S")),
                            Style::default().fg(MUTED),
                        ));
                    }
                    lines.push(Line::from(row));
                }
                lines.push(Line::from(""));
            }
            ChatItem::Thought {
                text,
                collapsed,
                streaming,
                started_at,
                duration_ms,
            } => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let dur_str = if *streaming {
                    format!("{:.1}s", started_at.elapsed().as_secs_f32())
                } else if let Some(ms) = duration_ms {
                    format!("{:.1}s", (*ms as f32) / 1000.0)
                } else {
                    String::new()
                };

                if *streaming {
                    let sp = SPINNER_FRAMES[(tick as usize) % SPINNER_FRAMES.len()];
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!("{sp} Thinking… "),
                            Style::default()
                                .fg(ACCENT)
                                .add_modifier(Modifier::ITALIC | Modifier::BOLD),
                        ),
                        Span::styled(dur_str, Style::default().fg(MUTED)),
                    ]));
                } else {
                    let label = if dur_str.is_empty() {
                        "∴ Thought".to_string()
                    } else {
                        format!("∴ Thought for {dur_str}")
                    };
                    lines.push(Line::from(vec![
                        Span::styled(
                            label,
                            Style::default()
                                .fg(MUTED)
                                .add_modifier(Modifier::ITALIC),
                        ),
                        if *collapsed && !verbose_all {
                            Span::styled("  (Ctrl+O to show)", Style::default().fg(HAIRLINE))
                        } else {
                            Span::raw("")
                        },
                    ]));
                }

                if *streaming || !*collapsed || verbose_all {
                    let thought_lines: Vec<&str> = trimmed.lines().collect();
                    let max_visible = if verbose_all { usize::MAX } else { 14 };
                    let skip = if *streaming && thought_lines.len() > max_visible {
                        thought_lines.len() - max_visible
                    } else {
                        0
                    };
                    if skip > 0 {
                        lines.push(Line::from(vec![
                            Span::styled("  │ ", Style::default().fg(HAIRLINE)),
                            Span::styled(
                                format!("… ({skip} earlier lines, Ctrl+O for full)"),
                                Style::default().fg(MUTED).add_modifier(Modifier::ITALIC),
                            ),
                        ]));
                    }
                    let slice = &thought_lines[skip..];
                    let take_n = slice.len().min(max_visible);
                    for tl in &slice[..take_n] {
                        lines.push(Line::from(vec![
                            Span::styled("  │ ", Style::default().fg(HAIRLINE)),
                            Span::styled(
                                (*tl).to_string(),
                                Style::default()
                                    .fg(SUBTLE)
                                    .add_modifier(Modifier::ITALIC),
                            ),
                        ]));
                    }
                    if !*streaming && slice.len() > take_n {
                        lines.push(Line::from(vec![
                            Span::styled("  │ ", Style::default().fg(HAIRLINE)),
                            Span::styled(
                                format!("… (+{} lines, Ctrl+O to expand)", slice.len() - take_n),
                                Style::default().fg(MUTED),
                            ),
                        ]));
                    }
                }
                lines.push(Line::from(""));
            }
            ChatItem::ToolCall(tc) => {
                let (dot, dot_col) = match tc.status {
                    ToolStatus::Pending | ToolStatus::InProgress => (
                        SPINNER_FRAMES[(tick as usize) % SPINNER_FRAMES.len()],
                        ACCENT,
                    ),
                    ToolStatus::Completed => ("●", OK),
                    ToolStatus::Failed => ("●", ERR),
                };
                let label = if let Some(srv) = &tc.mcp_server {
                    format!("mcp:{srv}/{}", tc.name)
                } else {
                    tc.title.clone()
                };
                let dur = tc
                    .duration_ms
                    .map(|ms| {
                        if ms >= 1000 {
                            format!(" · {:.1}s", (ms as f64) / 1000.0)
                        } else {
                            format!(" · {ms}ms")
                        }
                    })
                    .unwrap_or_else(|| {
                        if verbose_all {
                            format!(" · {}", tc.kind)
                        } else {
                            String::new()
                        }
                    });

                let arg_inline = if !tc.input_preview.is_empty() && tc.input_preview.len() <= 68 {
                    format!("({})", tc.input_preview)
                } else {
                    String::new()
                };

                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{dot} "),
                        Style::default().fg(dot_col).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        label,
                        Style::default()
                            .fg(TEXT_PRIMARY)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(arg_inline, Style::default().fg(SUBTLE)),
                    Span::styled(dur, Style::default().fg(MUTED)),
                ]));

                if tc.input_preview.len() > 68 {
                    lines.push(Line::from(vec![
                        Span::styled("  ⎿  ", Style::default().fg(HAIRLINE)),
                        Span::styled(tc.input_preview.clone(), Style::default().fg(SUBTLE)),
                    ]));
                }

                if let Some(diff) = &tc.diff {
                    let max_diff = if verbose_all || !tc.collapsed { 80 } else { 18 };
                    lines.push(Line::from(vec![
                        Span::styled("  ⎿  ", Style::default().fg(HAIRLINE)),
                        Span::styled(
                            format!("Update({})", diff.path),
                            Style::default().fg(ACCENT_ALT),
                        ),
                    ]));
                    for dl in render_inline_file_diff(diff, max_diff) {
                        let style = if dl.starts_with('+') {
                            Style::default().fg(OK)
                        } else if dl.starts_with('-') {
                            Style::default().fg(ERR)
                        } else if dl.starts_with("@@") {
                            Style::default().fg(MUTED)
                        } else {
                            Style::default().fg(SUBTLE)
                        };
                        lines.push(Line::from(vec![Span::raw("     "), Span::styled(dl, style)]));
                    }
                } else if let Some(out_prev) = &tc.output_preview {
                    if verbose_all || !tc.collapsed {
                        for (idx, l) in out_prev.lines().take(16).enumerate() {
                            let conn = if idx == 0 { "  ⎿  " } else { "     " };
                            lines.push(Line::from(vec![
                                Span::styled(conn, Style::default().fg(HAIRLINE)),
                                Span::styled(l.to_string(), Style::default().fg(SUBTLE)),
                            ]));
                        }
                    } else {
                        let first = out_prev.lines().next().unwrap_or("").trim();
                        let line_cnt = out_prev.lines().count();
                        let summary = if line_cnt > 1 {
                            format!("{first}  (+{} lines, Ctrl+O)", line_cnt - 1)
                        } else {
                            first.to_string()
                        };
                        if !summary.is_empty() {
                            lines.push(Line::from(vec![
                                Span::styled("  ⎿  ", Style::default().fg(HAIRLINE)),
                                Span::styled(summary, Style::default().fg(MUTED)),
                            ]));
                        }
                    }
                }
                lines.push(Line::from(""));
            }
            ChatItem::Assistant {
                text,
                agent,
                streaming,
            } => {
                if verbose_all && !agent.is_empty() && agent != "vibe" && agent != "default" {
                    lines.push(Line::from(Span::styled(
                        format!("  [{agent}]"),
                        Style::default().fg(MUTED),
                    )));
                }
                render_claude_assistant_markdown(text, *streaming, tick, &mut lines);
                lines.push(Line::from(""));
            }
            ChatItem::System { text, is_error } => {
                let col = if *is_error { ERR } else { SUBTLE };
                let icon = if *is_error { "● " } else { "⎿  " };
                for l in text.lines() {
                    lines.push(Line::from(vec![
                        Span::styled(icon, Style::default().fg(col)),
                        Span::styled(l.to_string(), Style::default().fg(col)),
                    ]));
                }
                lines.push(Line::from(""));
            }
        }
    }

    if st.status == SessionStatus::Running
        && matches!(
            st.messages.last(),
            Some(ChatItem::User { .. }) | Some(ChatItem::ToolCall(_))
        )
    {
        let sp = SPINNER_FRAMES[(tick as usize) % SPINNER_FRAMES.len()];
        let secs = st
            .turn_started_at
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(0.0);
        lines.push(Line::from(vec![
            Span::styled(
                format!("{sp} Working… "),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("({secs:.1}s · Esc to interrupt)"),
                Style::default().fg(MUTED),
            ),
        ]));
    }

    // Exact pre-wrapping & viewport slicing: fixes scrolling 100% and avoids full-history layout!
    let wrapped = wrap_styled_lines(lines, text_area.width as usize);
    let viewport_h = text_area.height as usize;
    let total_rows = wrapped.len();
    let max_scroll = total_rows.saturating_sub(viewport_h);
    st.chat_max_scroll = max_scroll;

    if st.follow_bottom || st.chat_scroll >= max_scroll {
        st.chat_scroll = max_scroll;
        st.follow_bottom = true;
    }

    let start = st.chat_scroll.min(max_scroll);
    let end = (start + viewport_h).min(total_rows);
    let visible: Vec<Line<'static>> = wrapped[start..end].to_vec();

    f.render_widget(Paragraph::new(visible), text_area);
    render_vertical_scrollbar(f, area, total_rows, viewport_h, start, chat_focused);

    // Floating clickable "↓ Bottom" badge whenever user has scrolled up above latest output!
    if !st.follow_bottom && max_scroll > start {
        let behind = max_scroll - start;
        let label = format!(" ↓ {behind} lines below (click / End) ");
        let bw = (label.chars().count() as u16).min(area.width.saturating_sub(4));
        let bx = area.x + area.width.saturating_sub(bw + 2);
        let by = area.y + area.height.saturating_sub(1);
        let btn_rect = Rect::new(bx, by, bw, 1);
        app.hit_map.chat_jump_bottom_btn = Some(btn_rect);
        f.render_widget(
            Paragraph::new(Span::styled(
                label,
                Style::default()
                    .fg(Color::Black)
                    .bg(ACCENT)
                    .add_modifier(Modifier::BOLD),
            )),
            btn_rect,
        );
    }
}

fn render_permission_card(
    f: &mut Frame,
    area: Rect,
    app: &mut App,
    env_id: Option<&str>,
) {
    let Some(eid) = env_id else {
        return;
    };
    let Some(st) = app.sessions.get_state(eid) else {
        return;
    };
    let Some(perm) = st.pending_permissions.front() else {
        return;
    };

    let choices = [
        ("1. Yes, allow once", OK),
        ("2. Yes, always allow for this session", ACCENT_ALT),
        ("3. No, deny (Esc)", ERR),
    ];

    let opt_hint = perm
        .options
        .first()
        .map(|o| o.name.as_str())
        .unwrap_or("allow");
    let tc_tag = perm
        .tool_call_id
        .as_deref()
        .map(|id| format!(" [{id}]"))
        .unwrap_or_default();

    let mut lines = vec![Line::from(vec![
        Span::styled(
            format!(" {}{} ", perm.title, tc_tag),
            Style::default()
                .fg(TEXT_PRIMARY)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            perm.detail.lines().next().unwrap_or(opt_hint).to_string(),
            Style::default().fg(SUBTLE),
        ),
    ])];

    for (idx, (label, col)) in choices.iter().enumerate() {
        let sel = app.perm_cursor == idx;
        lines.push(Line::from(vec![
            Span::styled(
                if sel { " ❯ " } else { "   " },
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                (*label).to_string(),
                if sel {
                    Style::default().fg(*col).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(SUBTLE)
                },
            ),
        ]));
    }

    let card_rect = Rect::new(
        area.x + 1,
        area.y,
        area.width.saturating_sub(2),
        area.height,
    );
    app.hit_map.permission_card = Some(card_rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(WARN))
        .title(Span::styled(
            " ⚠ Permission Required (Click or ↑/↓ + Enter or 1/2/3) ",
            Style::default().fg(WARN).add_modifier(Modifier::BOLD),
        ));
    f.render_widget(Paragraph::new(lines).block(block), card_rect);
}

fn render_claude_prompt_and_status(f: &mut Frame, area: Rect, app: &mut App) {
    if area.height < 4 {
        return;
    }
    let input_h = area.height.saturating_sub(3);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(input_h),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(area);

    app.hit_map.input_box = Some(Rect::new(
        rows[0].x,
        rows[0].y,
        rows[0].width,
        rows[0].height + rows[1].height + rows[2].height,
    ));

    let focused = app.focus == FocusArea::Input;
    let chat_focused = app.focus == FocusArea::ChatStream;
    let line_color = if focused { ACCENT } else { HAIRLINE };
    let rule = "─".repeat(area.width.saturating_sub(2) as usize);

    if chat_focused {
        let badge = "── ● Chat Scroll Focused (↑/↓/PgUp/PgDn/Home/End · click input or `i` to type) ";
        let rem = area
            .width
            .saturating_sub(2 + badge.chars().count() as u16) as usize;
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(format!(" {badge}"), Style::default().fg(ACCENT)),
                Span::styled("─".repeat(rem), Style::default().fg(HAIRLINE)),
            ])),
            rows[0],
        );
    } else {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!(" {rule}"),
                Style::default().fg(line_color),
            ))),
            rows[0],
        );
    }

    f.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!(" {rule}"),
            Style::default().fg(if focused { ACCENT } else { HAIRLINE }),
        ))),
        rows[2],
    );

    let text = app.input.text();
    let prompt_area = Rect::new(
        rows[1].x + 1,
        rows[1].y,
        rows[1].width.saturating_sub(2),
        rows[1].height,
    );
    let display_lines: Vec<Line> = if text.is_empty() {
        vec![Line::from(vec![
            Span::styled(
                "❯ ",
                Style::default()
                    .fg(if focused { ACCENT } else { MUTED })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                if focused {
                    "Ask Kiro anything, or type / for commands…"
                } else {
                    "Click here (or press `i`) to type…"
                },
                Style::default().fg(MUTED),
            ),
        ])]
    } else {
        app.input
            .lines()
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let pfx = if i == 0 { "❯ " } else { "  " };
                Line::from(vec![
                    Span::styled(
                        pfx,
                        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(l.clone(), Style::default().fg(TEXT_PRIMARY)),
                ])
            })
            .collect()
    };

    let (cur_row, cur_col) = app.input.cursor_row_col();
    let v_scroll = cur_row.saturating_sub(prompt_area.height.saturating_sub(1) as usize) as u16;
    f.render_widget(
        Paragraph::new(display_lines).scroll((v_scroll, 0)),
        prompt_area,
    );

    if focused && app.modal.is_none() {
        let sx = prompt_area.x + 2 + (cur_col as u16).min(prompt_area.width.saturating_sub(3));
        let sy = prompt_area.y
            + ((cur_row as u16).saturating_sub(v_scroll))
                .min(prompt_area.height.saturating_sub(1));
        f.set_cursor_position((sx, sy));
    }

    let mut status_spans = vec![Span::raw("  ")];
    if let Some(env) = app.active_env().cloned() {
        let proj_prefix = app
            .active_project()
            .map(|p| format!("{} / ", p.name))
            .unwrap_or_default();
        status_spans.push(Span::styled(
            format!("{proj_prefix}⎇ {} [{}]", env.branch, env.kind.short_badge()),
            Style::default()
                .fg(ACCENT_ALT)
                .add_modifier(Modifier::BOLD),
        ));
        if let Some(wt) = app.worktrees.iter().find(|w| w.path == env.path) {
            let dirty = wt.summary.compact_badge();
            if !dirty.is_empty() {
                status_spans.push(Span::styled(
                    format!(" {dirty}"),
                    Style::default().fg(WARN),
                ));
            }
        }

        if let Some(st) = app.sessions.get_state(&env.id) {
            status_spans.push(Span::styled("  ·  ", Style::default().fg(HAIRLINE)));
            status_spans.push(Span::styled(
                st.current_agent.clone(),
                Style::default()
                    .fg(TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            ));
            status_spans.push(Span::styled(
                format!(" ({})", st.current_model),
                Style::default().fg(SUBTLE),
            ));
            if st.current_effort != "-" && !st.current_effort.is_empty() {
                status_spans.push(Span::styled(
                    format!(" [{}]", st.current_effort),
                    Style::default().fg(ACCENT),
                ));
            }

            status_spans.push(Span::styled("  ·  ctx ", Style::default().fg(MUTED)));
            let (bar, bar_col) = mini_bar(st.context_pct, 5);
            status_spans.push(Span::styled(bar, Style::default().fg(bar_col)));
            status_spans.push(Span::styled(
                format!(" {:.1}%", st.context_pct),
                Style::default().fg(SUBTLE),
            ));

            status_spans.push(Span::styled("  ·  ", Style::default().fg(HAIRLINE)));
            status_spans.push(Span::styled(
                format!("{:.3} cr", st.session_credits),
                Style::default().fg(ACCENT),
            ));
            if app.telemetry.today_credits > 0.0 {
                status_spans.push(Span::styled(
                    format!(" (today {:.2})", app.telemetry.today_credits),
                    Style::default().fg(MUTED),
                ));
            }

            let mcp_ok = st
                .mcp_runtime
                .iter()
                .filter(|m| m.status == "connected")
                .count();
            let mcp_all = st.mcp_runtime.len().max(app.catalog.mcp_servers.len());
            status_spans.push(Span::styled("  ·  mcp ", Style::default().fg(MUTED)));
            status_spans.push(Span::styled(
                format!("{mcp_ok}/{mcp_all}"),
                Style::default().fg(if mcp_ok > 0 { OK } else { SUBTLE }),
            ));

            status_spans.push(Span::styled("  ·  ", Style::default().fg(HAIRLINE)));
            if st.autopilot {
                status_spans.push(Span::styled(
                    "⚡ Autopilot",
                    Style::default().fg(OK),
                ));
            } else {
                status_spans.push(Span::styled(
                    "🛡 Supervised",
                    Style::default().fg(WARN),
                ));
            }

            if !st.active_subagents.is_empty() {
                status_spans.push(Span::styled(
                    format!("  ·  {} subagents", st.active_subagents.len()),
                    Style::default().fg(ACCENT_ALT),
                ));
            }

            if st.mcp_restart_needed {
                status_spans.push(Span::styled(
                    "  ⚠ Ctrl+R reload MCP",
                    Style::default().fg(WARN).add_modifier(Modifier::BOLD),
                ));
            }
        }
    }

    f.render_widget(Paragraph::new(Line::from(status_spans)), rows[3]);
}

fn render_claude_assistant_markdown(
    markdown: &str,
    streaming: bool,
    tick: u64,
    out: &mut Vec<Line<'static>>,
) {
    let mut in_code_block = false;
    let mut first_content_line = true;

    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim_start();
        if trimmed.starts_with("```") {
            in_code_block = !in_code_block;
            if in_code_block {
                let lang = trimmed.trim_start_matches('`').trim();
                if !lang.is_empty() {
                    out.push(Line::from(vec![
                        Span::raw("  "),
                        Span::styled(
                            format!(" {lang} "),
                            Style::default().fg(MUTED).bg(CODE_BG),
                        ),
                    ]));
                }
            }
            continue;
        }

        if in_code_block {
            out.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    format!(" {raw_line} "),
                    Style::default().fg(ACCENT_ALT).bg(CODE_BG),
                ),
            ]));
            continue;
        }

        let bullet_prefix = if first_content_line {
            first_content_line = false;
            if streaming {
                let sp = SPINNER_FRAMES[(tick as usize) % SPINNER_FRAMES.len()];
                Span::styled(
                    format!("{sp} "),
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                )
            } else {
                Span::styled(
                    "● ",
                    Style::default()
                        .fg(TEXT_PRIMARY)
                        .add_modifier(Modifier::BOLD),
                )
            }
        } else {
            Span::raw("  ")
        };

        if let Some(h) = trimmed
            .strip_prefix("### ")
            .or_else(|| trimmed.strip_prefix("## "))
            .or_else(|| trimmed.strip_prefix("# "))
        {
            out.push(Line::from(vec![
                bullet_prefix,
                Span::styled(
                    h.to_string(),
                    Style::default()
                        .fg(TEXT_PRIMARY)
                        .add_modifier(Modifier::BOLD),
                ),
            ]));
        } else {
            let mut spans = vec![bullet_prefix];
            append_rich_inline_spans(raw_line, &mut spans);
            out.push(Line::from(spans));
        }
    }

    if first_content_line && streaming {
        let sp = SPINNER_FRAMES[(tick as usize) % SPINNER_FRAMES.len()];
        out.push(Line::from(Span::styled(
            format!("{sp} "),
            Style::default().fg(ACCENT),
        )));
    }
}

fn append_rich_inline_spans(line: &str, out: &mut Vec<Span<'static>>) {
    let mut in_code = false;
    for code_seg in line.split('`') {
        if in_code {
            if !code_seg.is_empty() {
                out.push(Span::styled(
                    code_seg.to_string(),
                    Style::default().fg(ACCENT_ALT).bg(CODE_BG),
                ));
            }
        } else if !code_seg.is_empty() {
            let mut in_bold = false;
            for bold_seg in code_seg.split("**") {
                if !bold_seg.is_empty() {
                    if in_bold {
                        out.push(Span::styled(
                            bold_seg.to_string(),
                            Style::default()
                                .fg(TEXT_PRIMARY)
                                .add_modifier(Modifier::BOLD),
                        ));
                    } else {
                        out.push(Span::styled(
                            bold_seg.to_string(),
                            Style::default().fg(TEXT_PRIMARY),
                        ));
                    }
                }
                in_bold = !in_bold;
            }
        }
        in_code = !in_code;
    }
}
