use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph};

use unicode_width::UnicodeWidthStr;

use crate::app::{App, McpToolFilter, ModalState, PickerChoice, ProjectPickerItem};
use crate::ui::theme::{
    ACCENT, ACCENT_ALT, BG_MODAL, BG_SELECT, ERR, HAIRLINE, MUTED, OK, SUBTLE, TEXT_PRIMARY, WARN,
};
use crate::ui::wrap::{render_vertical_scrollbar, wrap_styled_lines};

use crate::workspace::{shorten_home_path, slugify_env_to_branch};

pub fn render_modal(f: &mut Frame, area: Rect, app: &mut App, modal: &ModalState) {
    match modal {
        ModalState::ProjectPicker { query, cursor } => {
            let items = app.filtered_project_picker_items(query);
            let visible_items = items.len().clamp(1, 9);
            let modal_h = ((visible_items * 2) as u16 + 6).min(area.height.saturating_sub(2));
            let modal_w = 78.min(area.width.saturating_sub(4));
            let rect = centered_rect(modal_w, modal_h, area);
            app.hit_map.modal = Some(rect);
            f.render_widget(Clear, rect);

            let scan_note = if app.repos_scan_inflight {
                " · scanning repos…"
            } else {
                ""
            };
            let title = format!(" Projects ({}{scan_note}) ", items.len());
            let block = modal_block(&title, ACCENT);
            let inner = block.inner(rect);
            f.render_widget(block, rect);

            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Min(2),
                    Constraint::Length(1),
                ])
                .split(inner);

            let prompt_line = if query.is_empty() {
                Line::from(vec![
                    Span::styled(" ❯ ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
                    Span::styled("_", Style::default().fg(TEXT_PRIMARY)),
                    Span::styled(
                        " Search project or type ~/path/ to browse…",
                        Style::default().fg(MUTED),
                    ),
                ])
            } else {
                Line::from(vec![
                    Span::styled(" ❯ ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
                    Span::styled(
                        format!("{query}_"),
                        Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
                    ),
                ])
            };
            f.render_widget(Paragraph::new(prompt_line), chunks[0]);
            f.render_widget(
                Paragraph::new(Span::styled(
                    "─".repeat(inner.width as usize),
                    Style::default().fg(HAIRLINE),
                )),
                chunks[1],
            );

            let list_area = chunks[2];
            app.hit_map.modal_list = Some(list_area);
            let vis_slots = ((list_area.height / 2) as usize).max(1);
            let sel = if items.is_empty() {
                0
            } else {
                (*cursor).min(items.len() - 1)
            };
            let offset = if sel >= vis_slots {
                sel + 1 - vis_slots
            } else {
                0
            };

            let mut list_lines: Vec<Line> = Vec::new();
            if items.is_empty() {
                list_lines.push(Line::from(Span::styled(
                    "   No matching projects. Type a path like ~/workspace/my-app or press Ctrl+O.",
                    Style::default().fg(MUTED),
                )));
            } else {
                for (idx, item) in items.iter().enumerate().skip(offset).take(vis_slots) {
                    let is_sel = idx == sel;
                    let base = if is_sel {
                        Style::default().bg(BG_SELECT)
                    } else {
                        Style::default().bg(BG_MODAL)
                    };
                    let marker = if is_sel { " ▸ " } else { "   " };
                    let (title_text, badge_text, badge_color, subtitle) = match item {
                        ProjectPickerItem::Saved {
                            name,
                            path,
                            env_count,
                            is_active,
                            ..
                        } => (
                            name.clone(),
                            if *is_active {
                                format!("● active · {env_count} env")
                            } else {
                                format!("○ {env_count} env")
                            },
                            if *is_active { OK } else { SUBTLE },
                            shorten_home_path(path),
                        ),
                        ProjectPickerItem::Discovered { name, path } => (
                            name.clone(),
                            "+ add".to_string(),
                            ACCENT,
                            shorten_home_path(path),
                        ),
                        ProjectPickerItem::BrowseDir { name, path, is_git } => (
                            format!("{name}/"),
                            if *is_git {
                                "git · + add".to_string()
                            } else {
                                "folder".to_string()
                            },
                            if *is_git { OK } else { MUTED },
                            shorten_home_path(path),
                        ),
                        ProjectPickerItem::OpenFinderDialog => (
                            "Browse folder in Finder…".to_string(),
                            "Ctrl+O".to_string(),
                            ACCENT_ALT,
                            "Open native macOS folder picker".to_string(),
                        ),
                        ProjectPickerItem::AddCustomPath { path } => (
                            format!("Add path `{path}`"),
                            "Enter".to_string(),
                            ACCENT,
                            "Open git repository at this path".to_string(),
                        ),
                    };
                    list_lines.push(Line::from(vec![
                        Span::styled(marker, base.fg(ACCENT).add_modifier(Modifier::BOLD)),
                        Span::styled(
                            title_text,
                            base.fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(format!("  [{badge_text}]"), base.fg(badge_color)),
                    ]));
                    list_lines.push(Line::from(vec![
                        Span::styled("     ", base),
                        Span::styled(subtitle, base.fg(MUTED)),
                    ]));
                }
            }
            f.render_widget(Paragraph::new(list_lines), list_area);
            if items.len() > vis_slots {
                render_vertical_scrollbar(f, list_area, items.len(), vis_slots, offset, true);
            }

            let footer = if cfg!(target_os = "macos") {
                " ↑/↓ · Enter open · Tab dir · Ctrl+O Finder · Ctrl+D/Del remove · Esc"
            } else {
                " ↑/↓ · Enter open · Tab dir · Ctrl+D/Del remove · Esc"
            };
            f.render_widget(
                Paragraph::new(Span::styled(footer, Style::default().fg(MUTED))),
                chunks[3],
            );
        }
        ModalState::NewEnvironment {
            project_name,
            name,
            branch,
            is_worktree,
            open_term,
            field,
            ..
        } => {
            let rect = centered_rect(72, 13, area);
            app.hit_map.modal = Some(rect);
            f.render_widget(Clear, rect);
            let auto_branch = if branch.trim().is_empty() && !name.trim().is_empty() {
                slugify_env_to_branch(name)
            } else {
                branch.clone()
            };
            let mode_lbl = if *is_worktree {
                "[● Worktree — isolated folder, parallel]   [○ Branch]"
            } else {
                "[○ Worktree]   [● Branch — main folder, auto-stash]"
            };
            let lines = vec![
                Line::from(""),
                Line::from(vec![
                    Span::styled(
                        if *field == 0 { " ▸ Task Name: " } else { "   Task Name: " },
                        Style::default().fg(ACCENT),
                    ),
                    Span::styled(
                        if name.is_empty() && *field != 0 {
                            "e.g. додавання продуктів".to_string()
                        } else {
                            format!("{name}{}", if *field == 0 { "_" } else { "" })
                        },
                        Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(vec![
                    Span::styled(
                        if *field == 1 { " ▸ Branch:    " } else { "   Branch:    " },
                        Style::default().fg(ACCENT),
                    ),
                    Span::styled(
                        if branch.is_empty() && *field != 1 {
                            format!("{auto_branch} (auto)")
                        } else {
                            format!("{branch}{}", if *field == 1 { "_" } else { "" })
                        },
                        Style::default().fg(if branch.is_empty() && *field != 1 {
                            SUBTLE
                        } else {
                            ACCENT_ALT
                        }),
                    ),
                ]),
                Line::from(vec![
                    Span::styled(
                        if *field == 2 { " ▸ Mode:      " } else { "   Mode:      " },
                        Style::default().fg(ACCENT),
                    ),
                    Span::styled(mode_lbl, Style::default().fg(OK)),
                ]),
                Line::from(vec![
                    Span::styled("   Open PTY:  ", Style::default().fg(MUTED)),
                    Span::styled(
                        if *open_term {
                            "[x] yes (Ctrl+T toggle)"
                        } else {
                            "[ ] no  (Ctrl+T toggle)"
                        },
                        Style::default().fg(ACCENT_ALT),
                    ),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    "   Tab: next field · Space (on Mode): switch Worktree/Branch · Enter: create · Esc",
                    Style::default().fg(MUTED),
                )),
            ];
            f.render_widget(
                Paragraph::new(lines)
                    .block(modal_block(&format!(" + New Environment in `{project_name}` "), OK)),
                rect,
            );
        }
        ModalState::RenameItem { label, value, .. } => {
            let rect = centered_rect(60, 8, area);
            app.hit_map.modal = Some(rect);
            f.render_widget(Clear, rect);
            let lines = vec![
                Line::from(""),
                Line::from(vec![
                    Span::styled(" ❯ ", Style::default().fg(ACCENT)),
                    Span::styled(
                        format!("{value}_"),
                        Style::default().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    "   Enter: save rename · Esc: cancel",
                    Style::default().fg(MUTED),
                )),
            ];
            f.render_widget(
                Paragraph::new(lines).block(modal_block(&format!(" Rename {label} "), ACCENT)),
                rect,
            );
        }
        ModalState::WorktreePalette {
            query,
            cursor,
            open_term,
        } => {
            let matches = app.filtered_worktree_palette_items(query);
            let h = ((matches.len() as u16) * 2 + 8).clamp(11, area.height.saturating_sub(4));
            let rect = centered_rect(72, h, area);
            app.hit_map.modal = Some(rect);
            f.render_widget(Clear, rect);

            let block = modal_block(
                " ⎇ Worktrees — Switch or Type New Branch (Enter select/create · Ctrl+T PTY · Esc) ",
                ACCENT,
            );
            let inner = block.inner(rect);
            f.render_widget(block, rect);

            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(2),
                    Constraint::Min(4),
                    Constraint::Length(1),
                ])
                .split(inner);

            let search_line = Line::from(vec![
                Span::styled(" ❯ ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
                Span::styled(
                    if query.is_empty() {
                        "Filter existing or type new branch name…".to_string()
                    } else {
                        query.clone()
                    },
                    Style::default().fg(if query.is_empty() { MUTED } else { TEXT_PRIMARY }),
                ),
                if *open_term {
                    Span::styled("   [+PTY ON]", Style::default().fg(OK))
                } else {
                    Span::raw("")
                },
            ]);
            f.render_widget(Paragraph::new(search_line), chunks[0]);

            let items: Vec<ListItem> = matches
                .iter()
                .map(|(is_create, title, subtitle)| {
                    let badge = if *is_create {
                        Span::styled(" + create ", Style::default().fg(OK).add_modifier(Modifier::BOLD))
                    } else {
                        Span::styled(" ⎇ switch ", Style::default().fg(ACCENT_ALT))
                    };
                    ListItem::new(vec![
                        Line::from(vec![
                            badge,
                            Span::styled(
                                title.clone(),
                                Style::default()
                                    .fg(TEXT_PRIMARY)
                                    .add_modifier(Modifier::BOLD),
                            ),
                        ]),
                        Line::from(Span::styled(
                            format!("          {subtitle}"),
                            Style::default().fg(MUTED),
                        )),
                    ])
                })
                .collect();

            app.hit_map.modal_list = Some(chunks[1]);
            let mut st = ListState::default();
            if !matches.is_empty() {
                st.select(Some((*cursor).min(matches.len() - 1)));
            }
            f.render_stateful_widget(
                List::new(items).highlight_style(Style::default().bg(BG_SELECT)),
                chunks[1],
                &mut st,
            );

            f.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    " ↑/↓ select · Enter confirm · Ctrl+D delete selected · Ctrl+T also open PTY",
                    Style::default().fg(MUTED),
                ))),
                chunks[2],
            );
        }
        ModalState::ConfirmDeleteWorktree {
            path,
            branch_label,
            is_dirty,
        } => {
            let rect = centered_rect(64, 10, area);
            app.hit_map.modal = Some(rect);
            f.render_widget(Clear, rect);
            let mut lines = vec![
                Line::from(""),
                Line::from(vec![
                    Span::styled(" Remove worktree ", Style::default().fg(SUBTLE)),
                    Span::styled(
                        branch_label.clone(),
                        Style::default()
                            .fg(TEXT_PRIMARY)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("?", Style::default().fg(SUBTLE)),
                ]),
                Line::from(Span::styled(
                    format!(" {}", path.display()),
                    Style::default().fg(MUTED),
                )),
                Line::from(""),
            ];
            if *is_dirty {
                lines.push(Line::from(Span::styled(
                    " ⚠ Uncommitted changes detected — press `F` to force delete.",
                    Style::default().fg(WARN).add_modifier(Modifier::BOLD),
                )));
                lines.push(Line::from(Span::styled(
                    " [F] Force delete (stops Kiro + PTY)    [Esc] Cancel",
                    Style::default().fg(ERR),
                )));
            } else {
                lines.push(Line::from(Span::styled(
                    " [Enter / y] Confirm delete    [Esc] Cancel",
                    Style::default().fg(OK),
                )));
            }
            let block = modal_block(" Delete Worktree ", ERR);
            f.render_widget(Paragraph::new(lines).block(block), rect);
        }
        ModalState::ConfirmRemoveProject {
            project_name,
            root_path,
            env_count,
            ..
        } => {
            let rect = centered_rect(66, 10, area);
            app.hit_map.modal = Some(rect);
            f.render_widget(Clear, rect);
            let lines = vec![
                Line::from(""),
                Line::from(vec![
                    Span::styled(" Remove project ", Style::default().fg(SUBTLE)),
                    Span::styled(
                        project_name.clone(),
                        Style::default()
                            .fg(TEXT_PRIMARY)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!(" ({env_count} env) from list?"),
                        Style::default().fg(SUBTLE),
                    ),
                ]),
                Line::from(Span::styled(
                    format!(" {}", shorten_home_path(root_path)),
                    Style::default().fg(MUTED),
                )),
                Line::from(Span::styled(
                    " Stops its Kiro sessions & PTYs. Repository files on disk are NOT deleted.",
                    Style::default().fg(SUBTLE),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    " [Enter / y] Remove from list    [Esc / n] Cancel",
                    Style::default().fg(OK),
                )),
            ];
            let block = modal_block(" Remove Project ", WARN);
            f.render_widget(Paragraph::new(lines).block(block), rect);
        }
        ModalState::CommitStaged { message } => {
            let rect = centered_rect(64, 8, area);
            app.hit_map.modal = Some(rect);
            f.render_widget(Clear, rect);
            let lines = vec![
                Line::from(""),
                Line::from(vec![
                    Span::styled(" ❯ ", Style::default().fg(ACCENT)),
                    Span::styled(
                        format!("{message}_"),
                        Style::default()
                            .fg(TEXT_PRIMARY)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    "   Enter: git commit · Esc: cancel",
                    Style::default().fg(MUTED),
                )),
            ];
            let block = modal_block(" Git Commit Message ", ACCENT);
            f.render_widget(Paragraph::new(lines).block(block), rect);
        }
        ModalState::SearchablePicker {
            title,
            config_id: _,
            query,
            choices,
            cursor,
        } => {
            let filtered = filter_picker_choices(choices, query);
            let h = ((filtered.len() as u16) * 2 + 7).clamp(10, area.height.saturating_sub(4));
            let rect = centered_rect(74, h, area);
            app.hit_map.modal = Some(rect);
            f.render_widget(Clear, rect);

            let block = modal_block(&format!(" {title} (type to filter · Enter select · Esc) "), ACCENT);
            let inner = block.inner(rect);
            f.render_widget(block, rect);

            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(2), Constraint::Min(4)])
                .split(inner);

            f.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(" ❯ ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
                    Span::styled(
                        if query.is_empty() {
                            "Search…".to_string()
                        } else {
                            query.clone()
                        },
                        Style::default().fg(if query.is_empty() { MUTED } else { TEXT_PRIMARY }),
                    ),
                ])),
                chunks[0],
            );

            let items: Vec<ListItem> = filtered
                .iter()
                .map(|c| {
                    let mut row1 = vec![
                        Span::styled(
                            if c.is_current { " ● " } else { "   " },
                            Style::default().fg(OK),
                        ),
                        Span::styled(
                            c.name.clone(),
                            Style::default()
                                .fg(TEXT_PRIMARY)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ];
                    if !c.badge.is_empty() {
                        row1.push(Span::styled(
                            format!("  {}", c.badge),
                            Style::default().fg(ACCENT_ALT),
                        ));
                    }
                    ListItem::new(vec![
                        Line::from(row1),
                        Line::from(Span::styled(
                            format!("   {}", truncate(&c.description, 64)),
                            Style::default().fg(MUTED),
                        )),
                    ])
                })
                .collect();

            let mut st = ListState::default();
            app.hit_map.modal_list = Some(chunks[1]);
            if !filtered.is_empty() {
                st.select(Some((*cursor).min(filtered.len() - 1)));
            }
            f.render_stateful_widget(
                List::new(items).highlight_style(Style::default().bg(BG_SELECT)),
                chunks[1],
                &mut st,
            );
        }
        ModalState::ResumePicker { sessions, cursor } => {
            let h = (sessions.len() as u16 * 2 + 5).clamp(8, area.height.saturating_sub(4));
            let rect = centered_rect(72, h, area);
            app.hit_map.modal = Some(rect);
            let block_for_inner = modal_block(
                " Sessions [Enter:resume · f:fork · d:delete · n:new · Esc] ",
                ACCENT,
            );
            app.hit_map.modal_list = Some(block_for_inner.inner(rect));
            f.render_widget(Clear, rect);
            let items: Vec<ListItem> = if sessions.is_empty() {
                vec![ListItem::new(Line::from(Span::styled(
                    " No saved sessions returned by kiro-cli for this worktree.",
                    Style::default().fg(MUTED),
                )))]
            } else {
                sessions
                    .iter()
                    .map(|s| {
                        ListItem::new(vec![
                            Line::from(vec![
                                Span::styled(
                                    format!(" {} ", s.title),
                                    Style::default()
                                        .fg(TEXT_PRIMARY)
                                        .add_modifier(Modifier::BOLD),
                                ),
                                Span::styled(
                                    format!("({})", s.updated_at),
                                    Style::default().fg(MUTED),
                                ),
                            ]),
                            Line::from(Span::styled(
                                format!("   {} · {}", s.session_id, s.cwd),
                                Style::default().fg(ACCENT_ALT),
                            )),
                        ])
                    })
                    .collect()
            };
            let mut st = ListState::default();
            if !sessions.is_empty() {
                st.select(Some((*cursor).min(sessions.len() - 1)));
            }
            let list = List::new(items)
                .block(block_for_inner)
                .highlight_style(Style::default().bg(BG_SELECT));
            f.render_stateful_widget(list, rect, &mut st);
        }
        ModalState::McpToolsBrowser {
            server_name,
            query,
            filter,
            cursor,
        } => {
            let all_tools = app.mcp_tools_for_server(server_name);
            let enabled_cnt = all_tools.iter().filter(|t| !t.effective_disabled).count();
            let disabled_cnt = all_tools.len().saturating_sub(enabled_cnt);
            let filtered = app.filtered_mcp_tools(server_name, query, *filter);

            let rect = centered_rect(
                area.width.saturating_sub(8).min(92),
                area.height.saturating_sub(4).min(30),
                area,
            );
            app.hit_map.modal = Some(rect);
            f.render_widget(Clear, rect);

            let srv_row = app
                .merged_mcp_rows()
                .into_iter()
                .find(|r| &r.name == server_name);
            let srv_status = srv_row
                .as_ref()
                .map(|r| format!("{} · {}", r.status, r.scope))
                .unwrap_or_else(|| "mcp".to_string());

            let block = modal_block(
                &format!(" MCP Tools — {server_name} ({srv_status}) "),
                ACCENT,
            );
            let inner = block.inner(rect);
            f.render_widget(block, rect);

            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(2),
                    Constraint::Length(2),
                    Constraint::Min(4),
                    Constraint::Length(2),
                ])
                .split(inner);

            // Filter tabs: All / Enabled / Disabled (clickable + Tab!)
            let filter_tabs = [
                (
                    McpToolFilter::All,
                    format!(" All ({}) ", all_tools.len()),
                ),
                (
                    McpToolFilter::EnabledOnly,
                    format!(" ● Enabled ({enabled_cnt}) "),
                ),
                (
                    McpToolFilter::DisabledOnly,
                    format!(" ○ Disabled ({disabled_cnt}) "),
                ),
            ];
            let mut f_spans = vec![Span::raw(" ")];
            let mut fx = chunks[0].x + 1;
            for (ft, label) in filter_tabs {
                let w = UnicodeWidthStr::width(label.as_str()) as u16;
                app.hit_map
                    .mcp_filter_tabs
                    .push((Rect::new(fx, chunks[0].y, w, 1), ft));
                fx = fx.saturating_add(w + 1);
                let style = if *filter == ft {
                    Style::default()
                        .fg(Color::Black)
                        .bg(ACCENT)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(SUBTLE).bg(HAIRLINE)
                };
                f_spans.push(Span::styled(label, style));
                f_spans.push(Span::raw(" "));
            }
            if let Some(r) = &srv_row
                && let Some(p) = &r.source_path
            {
                f_spans.push(Span::styled(
                    format!(" │ {}", p.display()),
                    Style::default().fg(MUTED),
                ));
            }
            f.render_widget(Paragraph::new(Line::from(f_spans)), chunks[0]);

            // Search input
            f.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(" ❯ ", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
                    Span::styled(
                        if query.is_empty() {
                            "Filter tools by name or description…".to_string()
                        } else {
                            query.clone()
                        },
                        Style::default().fg(if query.is_empty() { MUTED } else { TEXT_PRIMARY }),
                    ),
                ])),
                chunks[1],
            );

            app.hit_map.modal_list = Some(chunks[2]);
            let items: Vec<ListItem> = if filtered.is_empty() {
                vec![ListItem::new(vec![
                    Line::from(Span::styled(
                        " No tools match this filter (or server is not connected yet).",
                        Style::default().fg(MUTED),
                    )),
                    Line::from(Span::styled(
                        " Tip: press Ctrl+P to query `kiro-cli mcp status`, or Ctrl+S to enable server.",
                        Style::default().fg(SUBTLE),
                    )),
                ])]
            } else {
                filtered
                    .iter()
                    .map(|t| {
                        let (dot, state_lbl, state_col) = if t.server_disabled {
                            ("○", "[SERVER OFF]", MUTED)
                        } else if t.in_disabled_tools || t.runtime_disabled {
                            ("○", "[DISABLED]", ERR)
                        } else {
                            ("●", "[ENABLED]", OK)
                        };
                        let mut row1 = vec![
                            Span::styled(
                                format!(" {dot} "),
                                Style::default().fg(state_col).add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(
                                t.name.clone(),
                                Style::default()
                                    .fg(if t.effective_disabled {
                                        SUBTLE
                                    } else {
                                        TEXT_PRIMARY
                                    })
                                    .add_modifier(Modifier::BOLD),
                            ),
                            Span::styled(
                                format!("  {state_lbl}"),
                                Style::default().fg(state_col),
                            ),
                        ];
                        if t.auto_approved {
                            row1.push(Span::styled(
                                "  [⚡ autoApprove]",
                                Style::default().fg(ACCENT),
                            ));
                        }
                        if t.used_count > 0 {
                            row1.push(Span::styled(
                                format!("  · {}x used", t.used_count),
                                Style::default().fg(ACCENT_ALT),
                            ));
                        }
                        if !t.params.is_empty() {
                            row1.push(Span::styled(
                                format!("  ({})", truncate(&t.params.join(", "), 34)),
                                Style::default().fg(MUTED),
                            ));
                        }

                        ListItem::new(vec![
                            Line::from(row1),
                            Line::from(Span::styled(
                                format!(
                                    "     {}",
                                    if t.description.is_empty() {
                                        "(configured in mcp.json)".to_string()
                                    } else {
                                        truncate(&t.description, 76)
                                    }
                                ),
                                Style::default().fg(MUTED),
                            )),
                        ])
                    })
                    .collect()
            };

            let mut st = ListState::default();
            if !filtered.is_empty() {
                st.select(Some((*cursor).min(filtered.len() - 1)));
            }
            f.render_stateful_widget(
                List::new(items).highlight_style(Style::default().bg(BG_SELECT)),
                chunks[2],
                &mut st,
            );

            let footer = vec![
                Line::from(Span::styled(
                    " Enter / Click: toggle tool enabled/disabled (`disabledTools` in mcp.json) · Tab: filter All/On/Off",
                    Style::default().fg(SUBTLE),
                )),
                Line::from(Span::styled(
                    " Ctrl+A: toggle `autoApprove` · Ctrl+S: toggle server · Ctrl+P: `kiro-cli mcp status` · Ctrl+R: reload · Esc",
                    Style::default().fg(MUTED),
                )),
            ];
            f.render_widget(Paragraph::new(footer), chunks[3]);
        }
        ModalState::FileViewer {
            title,
            content,
            scroll,
        } => {
            let rect = centered_rect(
                area.width.saturating_sub(8).min(96),
                area.height.saturating_sub(4).min(34),
                area,
            );
            app.hit_map.modal = Some(rect);
            f.render_widget(Clear, rect);
            let block = modal_block(
                &format!(" {title} (Wheel/j/k scroll · Esc/click outside close) "),
                ACCENT,
            );
            let inner = block.inner(rect);
            f.render_widget(block, rect);
            let lines: Vec<Line> = content
                .lines()
                .map(|l| Line::from(Span::styled(l.to_string(), Style::default().fg(SUBTLE))))
                .collect();
            let wrapped = wrap_styled_lines(lines, inner.width.saturating_sub(1) as usize);
            let total = wrapped.len();
            let vh = inner.height as usize;
            let max_scroll = total.saturating_sub(vh);
            let start = (*scroll as usize).min(max_scroll);
            let end = (start + vh).min(total);
            f.render_widget(Paragraph::new(wrapped[start..end].to_vec()), inner);
            render_vertical_scrollbar(f, inner, total, vh, start, true);
        }
        ModalState::Help { scroll } => {
            let rect = centered_rect(
                area.width.saturating_sub(6).min(88),
                area.height.saturating_sub(4).min(32),
                area,
            );
            app.hit_map.modal = Some(rect);
            f.render_widget(Clear, rect);
            let help_lines = vec![
                Line::from(Span::styled(
                    " Quick Shortcuts (work directly while typing!)",
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                )),
                Line::from("   /                       Open interactive command palette (↑/↓ + Enter)"),
                Line::from("   Ctrl+O                  Expand / collapse all Kiro thoughts & tool outputs"),
                Line::from("   Ctrl+B / Ctrl+I         Toggle left Worktrees rail / right Inspector (MCP, Agents, Skills)"),
                Line::from("   Drag divider ⇔          Resize Worktrees, MCP/Agents Inspector, or Git split with mouse!"),
                Line::from("   Alt+[ / Alt+]           Resize left Worktrees sidebar width via keyboard"),
                Line::from("   Alt+- / Alt+=           Resize right MCP/Agents Inspector width via keyboard"),
                Line::from("   Ctrl+W                  Focus Projects/Worktrees rail (`+` new, `d` remove, `Enter` switch)"),
                Line::from("   Ctrl+G                  Toggle Git Diff & Commits (press again → Chat)"),
                Line::from("   Ctrl+T                  Toggle PTY Terminal (press again → Chat)"),
                Line::from("   Ctrl+]                  Return to Chat Input from anywhere (incl. live PTY)"),
                Line::from("   Ctrl+\\ / Ctrl+Tab       Cycle views: Chat → Git → Term → Chat"),
                Line::from("   Alt+1/2/3 · Ctrl+1/2/3  Direct switch: Chat / Git / PTY Terminal"),
                Line::from("   Ctrl+R                  Restart active `kiro-cli acp` session"),
                Line::from("   Ctrl+Q                  Quit cleanly (terminates all ACP process groups & PTYs)"),
                Line::from(""),
                Line::from(Span::styled(
                    " Slash Commands",
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                )),
                Line::from("   /wt                     Open Worktree switcher / creator modal"),
                Line::from("   /wt <branch> [--from <base>] [--term] [--carry]"),
                Line::from("                           Create `<repo>.worktrees/<slug>` & switch Kiro immediately"),
                Line::from("   /wt rm [name] [--force] Stop session + PTY and delete worktree"),
                Line::from("   /agent · /model         Searchable Agent & Model pickers (shows credit multipliers!)"),
                Line::from("   /effort · /thoughts     Switch reasoning effort or toggle thoughts expansion"),
                Line::from("   /mcp · /mcp tools [srv] Browse all MCP tools (see enabled ● vs disabled ○ & toggle!)"),
                Line::from("   /autopilot [on|off]     Toggle Autopilot vs Supervised mode"),
                Line::from("   /new · /resume · /fork · /recap · /export · /compact"),
                Line::from("                           Full Kiro session lifecycle management"),
                Line::from("   /memory · /powers · /workflows · /settings · /whoami · /doctor"),
                Line::from("                           Full `kiro-cli` & ACP v3 capabilities"),
                Line::from("   @<filename>             Fuzzy-autocomplete workspace files right in prompt"),
                Line::from(""),
                Line::from(Span::styled(
                    " Permissions, Git & PTY Terminal",
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                )),
                Line::from("   ↑/↓ + Enter (or 1/2/3)  Approve once / Always allow / Deny when permission pops up"),
                Line::from("   Enter / Alt+Enter       Send prompt / insert newline"),
                Line::from("   Esc                     Interrupt running turn, or enter scroll/nav mode (`i` to return)"),
                Line::from("   s / S / m / B (in Git)  Stage file / Stage all / Commit / Compare base...HEAD"),
                Line::from("   Ctrl+] / Ctrl+T (PTY)   Return to Chat from live PTY (Ctrl+G → Git, Ctrl+\\ → cycle)"),
                Line::from("   T (in nav mode)         Suspend TUI into full-screen `$SHELL` in active worktree"),
            ];
            let block = modal_block(
                " kiro-code Guide (Wheel/j/k scroll · Esc/click outside close) ",
                ACCENT,
            );
            let inner = block.inner(rect);
            f.render_widget(block, rect);
            let total = help_lines.len();
            let vh = inner.height as usize;
            let max_scroll = total.saturating_sub(vh);
            let start = (*scroll as usize).min(max_scroll);
            let end = (start + vh).min(total);
            f.render_widget(Paragraph::new(help_lines[start..end].to_vec()), inner);
            render_vertical_scrollbar(f, inner, total, vh, start, true);
        }
    }
}

pub fn filter_picker_choices<'a>(choices: &'a [PickerChoice], query: &str) -> Vec<&'a PickerChoice> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return choices.iter().collect();
    }
    choices
        .iter()
        .filter(|c| {
            c.name.to_lowercase().contains(&q)
                || c.value.to_lowercase().contains(&q)
                || c.description.to_lowercase().contains(&q)
                || c.badge.to_lowercase().contains(&q)
        })
        .collect()
}

fn modal_block(title: &str, border_col: Color) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .style(Style::default().bg(BG_MODAL))
        .border_style(Style::default().fg(HAIRLINE))
        .title(Span::styled(
            title.to_string(),
            Style::default()
                .fg(border_col)
                .add_modifier(Modifier::BOLD),
        ))
}

fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let w = width.min(area.width.saturating_sub(2)).max(20);
    let h = height.min(area.height.saturating_sub(2)).max(6);
    let vert = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(area.height.saturating_sub(h) / 2),
            Constraint::Length(h),
            Constraint::Min(0),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(area.width.saturating_sub(w) / 2),
            Constraint::Length(w),
            Constraint::Min(0),
        ])
        .split(vert[1])[1]
}

fn truncate(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}
