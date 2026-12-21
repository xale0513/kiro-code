use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::acp::FrameDirection;
use crate::app::{App, DragTarget, FocusArea, InspectorTab};
use crate::ui::theme::{
    ACCENT, ACCENT_ALT, BG_SELECT, ERR, HAIRLINE, MUTED, OK, SUBTLE, TEXT_PRIMARY, WARN, mini_bar,
    title_style,
};
use crate::ui::wrap::{render_vertical_scrollbar, wrap_styled_lines};

pub fn render_inspector(f: &mut Frame, area: Rect, app: &mut App) {
    let focused = app.focus == FocusArea::Inspector;
    let dragging = app.drag_target == Some(DragTarget::RightInspector);
    app.hit_map.inspector = Some(area);
    let outer = Block::default()
        .borders(Borders::LEFT)
        .border_style(Style::default().fg(if dragging || focused {
            ACCENT
        } else {
            HAIRLINE
        }))
        .title(Span::styled(
            " ⇔ Inspector [Click/1..5 · Alt+-/= resize · Ctrl+I] ",
            title_style(focused || dragging),
        ));
    let inner = outer.inner(area);
    f.render_widget(outer, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(2), Constraint::Min(4)])
        .split(inner);

    let tabs = [
        (InspectorTab::Agent, " 1:Agt "),
        (InspectorTab::Skills, " 2:Skl "),
        (InspectorTab::Mcp, " 3:MCP "),
        (InspectorTab::HooksCredits, " 4:Cr/Hk "),
        (InspectorTab::Log, " 5:Log "),
    ];
    let mut tab_spans = Vec::new();
    let mut cx = chunks[0].x;
    for (t, label) in tabs {
        let w = UnicodeWidthStr::width(label) as u16;
        app.hit_map
            .inspector_tabs
            .push((Rect::new(cx, chunks[0].y, w, 1), t));
        cx = cx.saturating_add(w + 1);
        if app.inspector_tab == t {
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
    f.render_widget(Paragraph::new(Line::from(tab_spans)), chunks[0]);
    app.hit_map.inspector_body = Some(chunks[1]);

    match app.inspector_tab {
        InspectorTab::Agent => render_agent_tab(f, chunks[1], app),
        InspectorTab::Skills => render_skills_tab(f, chunks[1], app),
        InspectorTab::Mcp => render_mcp_tab(f, chunks[1], app),
        InspectorTab::HooksCredits => render_hooks_credits_tab(f, chunks[1], app),
        InspectorTab::Log => render_log_tab(f, chunks[1], app),
    }
}

fn render_agent_tab(f: &mut Frame, area: Rect, app: &mut App) {
    let entries = app.agent_inspector_entries();
    let st = app
        .active_env_id
        .as_deref()
        .and_then(|id| app.sessions.get_state(id));

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(5), Constraint::Min(4)])
        .split(area);
    app.hit_map.inspector_body = Some(chunks[1]);

    let mut summary = Vec::new();
    if let Some(s) = st {
        summary.push(Line::from(vec![
            Span::styled(" Active: ", Style::default().fg(MUTED)),
            Span::styled(
                s.current_agent.clone(),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
        ]));
        summary.push(Line::from(vec![
            Span::styled(" Model:  ", Style::default().fg(MUTED)),
            Span::styled(s.current_model.clone(), Style::default().fg(Color::White)),
            Span::styled(" · Effort: ", Style::default().fg(MUTED)),
            Span::styled(s.current_effort.clone(), Style::default().fg(ACCENT_ALT)),
        ]));
        let builtin_cnt = s.tool_tags.iter().filter(|t| t.source == "builtin").count();
        let mcp_cnt = s.tool_tags.iter().filter(|t| t.source == "mcp").count();
        let sample_tags: Vec<String> = s
            .tool_tags
            .iter()
            .take(3)
            .map(|t| format!("{} ({})", t.tag, truncate(&t.description, 18)))
            .collect();
        summary.push(Line::from(vec![
            Span::styled(" Tools:  ", Style::default().fg(MUTED)),
            Span::styled(
                format!("{builtin_cnt} builtin · {mcp_cnt} mcp"),
                Style::default().fg(SUBTLE),
            ),
        ]));
        if !sample_tags.is_empty() {
            summary.push(Line::from(Span::styled(
                format!("   {}", truncate(&sample_tags.join(", "), area.width as usize)),
                Style::default().fg(MUTED),
            )));
        }
        if let Some(w) = s.warnings.first() {
            summary.push(Line::from(Span::styled(
                format!(" ⚠ {w}"),
                Style::default().fg(WARN),
            )));
        }
    } else {
        summary.push(Line::from(Span::styled(
            " Session not started (press Enter on any agent to launch)",
            Style::default().fg(MUTED),
        )));
    }
    f.render_widget(Paragraph::new(summary), chunks[0]);

    let mut items = Vec::new();
    for entry in &entries {
        items.push(ListItem::new(vec![
            Line::from(vec![
                Span::styled(
                    if entry.is_active { " ● " } else { " ○ " },
                    Style::default().fg(if entry.is_active { OK } else { MUTED }),
                ),
                Span::styled(
                    entry.label.clone(),
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(if entry.is_active {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(
                    format!(" ({})", entry.badge),
                    Style::default().fg(ACCENT_ALT),
                ),
            ]),
            Line::from(Span::styled(
                format!("   {}", truncate(&entry.detail, area.width as usize)),
                Style::default().fg(MUTED),
            )),
        ]));
    }
    if items.is_empty() {
        items.push(ListItem::new(Line::from(Span::styled(
            " No agents discovered in .kiro/agents or ~/.kiro/agents",
            Style::default().fg(MUTED),
        ))));
    }

    let mut state = ListState::default();
    if !entries.is_empty() {
        state.select(Some(app.inspector_cursor.min(entries.len() - 1)));
    }
    let list = List::new(items).highlight_style(Style::default().bg(BG_SELECT));
    f.render_stateful_widget(list, chunks[1], &mut state);
}

fn render_skills_tab(f: &mut Frame, area: Rect, app: &App) {
    let entries = app.skills_inspector_entries();
    let mut items = Vec::new();
    for e in &entries {
        let icon_col = if e.matched {
            OK
        } else if e.is_runtime {
            ACCENT
        } else {
            MUTED
        };
        let icon = if e.matched {
            "★"
        } else if e.is_runtime {
            "●"
        } else {
            "·"
        };
        items.push(ListItem::new(vec![
            Line::from(vec![
                Span::styled(format!(" {icon} "), Style::default().fg(icon_col)),
                Span::styled(
                    e.title.clone(),
                    Style::default()
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!(" [{}]", e.badge), Style::default().fg(ACCENT_ALT)),
            ]),
            Line::from(Span::styled(
                format!("   {}", truncate(&e.subtitle, area.width as usize)),
                Style::default().fg(MUTED),
            )),
        ]));
    }
    if items.is_empty() {
        items.push(ListItem::new(Line::from(Span::styled(
            " No skills or steering files found (.kiro/skills, .kiro/steering)",
            Style::default().fg(MUTED),
        ))));
    }

    let mut state = ListState::default();
    if !entries.is_empty() {
        state.select(Some(app.inspector_cursor.min(entries.len() - 1)));
    }
    let list = List::new(items)
        .block(
            Block::default().title(Span::styled(
                " ★ matched · ● loaded · Enter view file ",
                Style::default().fg(MUTED),
            )),
        )
        .highlight_style(Style::default().bg(Color::Rgb(28, 38, 52)));
    f.render_stateful_widget(list, area, &mut state);
}

fn render_mcp_tab(f: &mut Frame, area: Rect, app: &mut App) {
    let rows = app.merged_mcp_rows();
    let st = app
        .active_env_id
        .as_deref()
        .and_then(|id| app.sessions.get_state(id));

    let restart_needed = st.map(|s| s.mcp_restart_needed).unwrap_or(false);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(if restart_needed { 2 } else { 1 }),
            Constraint::Min(4),
            Constraint::Length(7),
        ])
        .split(area);
    app.hit_map.inspector_body = Some(chunks[1]);

    let hdr = if restart_needed {
        Paragraph::new(vec![
            Line::from(Span::styled(
                " ⚠ mcp.json updated — press `R` or `Ctrl+R` to reload session",
                Style::default().fg(WARN).add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                " Enter/t: browse & toggle tools · Space: toggle server · p: CLI status",
                Style::default().fg(MUTED),
            )),
        ])
    } else {
        Paragraph::new(Line::from(Span::styled(
            " Enter/t: browse & toggle tools · Space: server on/off · p: CLI status",
            Style::default().fg(MUTED),
        )))
    };
    f.render_widget(hdr, chunks[0]);

    let mut items = Vec::new();
    for row in &rows {
        let (ic, col) = match row.status.as_str() {
            "connected" => ("●", OK),
            "connecting" => ("⠋", ACCENT),
            "failed" | "error" => ("✗", ERR),
            "disabled" => ("○", MUTED),
            _ => ("◌", SUBTLE),
        };
        let mut line1 = vec![
            Span::styled(format!(" {ic} "), Style::default().fg(col)),
            Span::styled(
                row.name.clone(),
                Style::default()
                    .fg(if row.disabled { MUTED } else { TEXT_PRIMARY })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" ({})", row.scope),
                Style::default().fg(ACCENT_ALT),
            ),
        ];
        if row.used_count > 0 {
            line1.push(Span::styled(
                format!(" · {}x", row.used_count),
                Style::default().fg(ACCENT),
            ));
        }

        let tools_badge = if row.enabled_tools + row.disabled_tools > 0 {
            format!("● {} on / ○ {} off", row.enabled_tools, row.disabled_tools)
        } else {
            format!("{} tools", row.tool_count)
        };

        let detail = if let Some(err) = &row.error {
            format!("   ✗ {}", truncate(err, area.width as usize))
        } else {
            format!(
                "   {} · {} · {}",
                row.status,
                tools_badge,
                truncate(&row.transport, 22)
            )
        };
        let detail_col = if row.error.is_some() { ERR } else { MUTED };

        items.push(ListItem::new(vec![
            Line::from(line1),
            Line::from(Span::styled(detail, Style::default().fg(detail_col))),
        ]));
    }
    if items.is_empty() {
        items.push(ListItem::new(Line::from(Span::styled(
            " No MCP servers configured in .kiro/settings/mcp.json or ~/.kiro/settings/mcp.json",
            Style::default().fg(MUTED),
        ))));
    }

    let sel_idx = if rows.is_empty() {
        0
    } else {
        app.inspector_cursor.min(rows.len() - 1)
    };
    let mut state = ListState::default();
    if !rows.is_empty() {
        state.select(Some(sel_idx));
    }
    let list = List::new(items).highlight_style(Style::default().bg(BG_SELECT));
    f.render_stateful_widget(list, chunks[1], &mut state);

    // Bottom preview: available tools (enabled vs disabled) for the currently selected MCP server!
    let mut tool_lines = Vec::new();
    if let Some(sel_row) = rows.get(sel_idx) {
        let srv_tools = app.mcp_tools_for_server(&sel_row.name);
        tool_lines.push(Line::from(vec![
            Span::styled(
                format!(" ── Tools of `{}` ", sel_row.name),
                Style::default().fg(SUBTLE).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("({} total · Enter to manage)", srv_tools.len()),
                Style::default().fg(MUTED),
            ),
        ]));
        if srv_tools.is_empty() {
            tool_lines.push(Line::from(Span::styled(
                " · (no tools reported yet — press `p` to probe via kiro-cli)",
                Style::default().fg(MUTED),
            )));
        } else {
            for t in srv_tools.iter().take(5) {
                let (dot, col, tag) = if t.effective_disabled {
                    ("○", ERR, " [OFF]")
                } else {
                    ("●", OK, " [ON]")
                };
                let auto = if t.auto_approved { " ⚡" } else { "" };
                tool_lines.push(Line::from(vec![
                    Span::styled(format!(" {dot} "), Style::default().fg(col)),
                    Span::styled(
                        t.name.clone(),
                        Style::default().fg(if t.effective_disabled {
                            MUTED
                        } else {
                            TEXT_PRIMARY
                        }),
                    ),
                    Span::styled(tag, Style::default().fg(col)),
                    Span::styled(auto, Style::default().fg(ACCENT)),
                ]));
            }
            if srv_tools.len() > 5 {
                tool_lines.push(Line::from(Span::styled(
                    format!("   … +{} more (press Enter to view all)", srv_tools.len() - 5),
                    Style::default().fg(ACCENT_ALT),
                )));
            }
        }
    } else {
        tool_lines.push(Line::from(Span::styled(
            " ── MCP Tools ──",
            Style::default().fg(MUTED),
        )));
    }
    f.render_widget(Paragraph::new(tool_lines), chunks[2]);
}

fn render_hooks_credits_tab(f: &mut Frame, area: Rect, app: &mut App) {
    let st = app
        .active_env_id
        .as_deref()
        .and_then(|id| app.sessions.get_state(id));

    let mut lines = Vec::new();
    lines.push(Line::from(Span::styled(
        " ── Credits Breakdown ──",
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    )));
    let cur_sess = st.map(|s| s.session_credits).unwrap_or(0.0);
    lines.push(Line::from(vec![
        Span::styled(" Active session: ", Style::default().fg(MUTED)),
        Span::styled(
            format!("{cur_sess:.3} cr"),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled(" Launch / Today: ", Style::default().fg(MUTED)),
        Span::styled(
            format!(
                "{:.2} cr / {:.2} cr",
                app.telemetry.launch_credits, app.telemetry.today_credits
            ),
            Style::default().fg(ACCENT),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled(" Repo all-time:  ", Style::default().fg(MUTED)),
        Span::styled(
            format!("{:.2} cr", app.telemetry.repo_total_credits),
            Style::default().fg(SUBTLE),
        ),
    ]));

    if !app.telemetry.by_agent.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            " By Agent:",
            Style::default().fg(SUBTLE),
        )));
        let mut ag: Vec<(&String, &f64)> = app.telemetry.by_agent.iter().collect();
        ag.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap_or(std::cmp::Ordering::Equal));
        for (name, cr) in ag.into_iter().take(4) {
            lines.push(Line::from(vec![
                Span::styled(format!("  · {name}: "), Style::default().fg(MUTED)),
                Span::styled(format!("{cr:.2} cr"), Style::default().fg(Color::White)),
            ]));
        }
    }

    if let Some(s) = st
        && let Some(bd) = &s.breakdown
    {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            " ── Context Window ──",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )));
        let (bar, col) = mini_bar(bd.usage_pct, 12);
        lines.push(Line::from(vec![
            Span::raw(" "),
            Span::styled(bar, Style::default().fg(col)),
            Span::styled(
                format!(" {:.1}% (compact @ {:.0}%)", bd.usage_pct, bd.threshold_pct),
                Style::default().fg(SUBTLE),
            ),
        ]));
        lines.push(Line::from(Span::styled(
            format!(
                " tools: {} builtin / {} mcp tok",
                bd.builtin_tool_tokens, bd.mcp_tool_tokens
            ),
            Style::default().fg(MUTED),
        )));
        lines.push(Line::from(Span::styled(
            format!(
                " chat:  {} prompt / {} reply / {} mem tok",
                bd.prompt_tokens, bd.response_tokens, bd.memory_tokens
            ),
            Style::default().fg(MUTED),
        )));
    }

    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        format!(" ── Hooks ({}) ──", app.catalog.hooks.len()),
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    )));
    if app.catalog.hooks.is_empty() {
        lines.push(Line::from(Span::styled(
            " (no hooks in .kiro/hooks or ~/.kiro/hooks)",
            Style::default().fg(MUTED),
        )));
    } else {
        for h in &app.catalog.hooks {
            let ic = if h.enabled { "●" } else { "○" };
            let col = if h.enabled { OK } else { MUTED };
            lines.push(Line::from(vec![
                Span::styled(format!(" {ic} "), Style::default().fg(col)),
                Span::styled(h.name.clone(), Style::default().fg(Color::White)),
                Span::styled(
                    format!(" [{} · {}]", h.trigger, h.scope.label()),
                    Style::default().fg(ACCENT_ALT),
                ),
            ]));
            lines.push(Line::from(Span::styled(
                format!(
                    "   {} ({})",
                    truncate(&h.action, area.width as usize),
                    h.path.file_name().and_then(|n| n.to_str()).unwrap_or("")
                ),
                Style::default().fg(MUTED),
            )));
        }
    }

    if !app.telemetry.recent_turns.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            " ── Recent Turns ──",
            Style::default().fg(SUBTLE),
        )));
        for rec in app.telemetry.recent_turns.iter().rev().take(5) {
            lines.push(Line::from(Span::styled(
                format!(
                    " {} · {} · {} · {:.3}cr",
                    rec.ts.with_timezone(&chrono::Local).format("%H:%M"),
                    rec.branch,
                    rec.agent,
                    rec.credits
                ),
                Style::default().fg(MUTED),
            )));
        }
    }

    let wrapped = wrap_styled_lines(lines, area.width.saturating_sub(1) as usize);
    let total = wrapped.len();
    let vh = area.height as usize;
    let max_scroll = total.saturating_sub(vh);
    app.inspector_cursor = app.inspector_cursor.min(max_scroll);
    let start = app.inspector_cursor;
    let end = (start + vh).min(total);

    f.render_widget(Paragraph::new(wrapped[start..end].to_vec()), area);
    render_vertical_scrollbar(
        f,
        area,
        total,
        vh,
        start,
        app.focus == FocusArea::Inspector,
    );
}

fn render_log_tab(f: &mut Frame, area: Rect, app: &mut App) {
    let Some(st) = app
        .active_env_id
        .as_deref()
        .and_then(|id| app.sessions.get_state(id))
    else {
        f.render_widget(
            Paragraph::new(" (no ACP frames yet)").style(Style::default().fg(MUTED)),
            area,
        );
        return;
    };

    let mut lines = Vec::new();
    if let Some(dir) = &st.log_dir {
        lines.push(Line::from(Span::styled(
            format!(" Kiro logDir: {dir}"),
            Style::default().fg(ACCENT_ALT),
        )));
    }
    for entry in st.raw_logs.iter().rev().take(120) {
        let (tag, col) = match entry.direction {
            FrameDirection::Send => ("→", ACCENT),
            FrameDirection::Recv => ("←", OK),
            FrameDirection::Stderr => ("!", WARN),
        };
        lines.push(Line::from(vec![
            Span::styled(
                format!("{} {tag} ", entry.ts.format("%H:%M:%S")),
                Style::default().fg(col),
            ),
            Span::styled(
                truncate(&entry.line, (area.width as usize).saturating_sub(12)),
                Style::default().fg(SUBTLE),
            ),
        ]));
    }

    let total = lines.len().max(1);
    let vh = area.height as usize;
    let max_scroll = total.saturating_sub(vh);
    app.inspector_cursor = app.inspector_cursor.min(max_scroll);
    let start = app.inspector_cursor;
    let end = (start + vh).min(lines.len());
    f.render_widget(Paragraph::new(lines[start..end].to_vec()), area);
    render_vertical_scrollbar(
        f,
        area,
        total,
        vh,
        start,
        app.focus == FocusArea::Inspector,
    );
}

fn truncate(s: &str, max_chars: usize) -> String {
    let max_chars = max_chars.max(8);
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}
