use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Widget};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, FocusArea};
use crate::ui::theme::{
    ACCENT, BG_SELECT, MUTED, SUBTLE, TEXT_PRIMARY, border_style, title_style,
};

pub fn render_term_pane(f: &mut Frame, area: Rect, app: &mut App) {
    let focused = app.focus == FocusArea::TermPane;
    app.hit_map.term_pane = Some(area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(4)])
        .split(area);

    let Some(env) = app.active_env().cloned() else {
        return;
    };

    // Render Term tabs bar (`Term #1`, `Term #2`, `+ New Term`, `×`)
    let tabs = app.ptys.tabs_for_env(&env.id).to_vec();
    let active_id = app.ptys.active_tab_id(&env.id);
    let mut spans = vec![Span::raw(" ")];
    let mut cx = chunks[0].x + 1;
    for t in &tabs {
        let is_act = Some(t.id) == active_id;
        let label = format!(" $ {} ", t.title);
        let w = UnicodeWidthStr::width(label.as_str()) as u16;
        app.hit_map
            .term_tabs
            .push((Rect::new(cx, chunks[0].y, w, 1), t.id));
        cx = cx.saturating_add(w);
        spans.push(Span::styled(
            label,
            if is_act {
                Style::default()
                    .fg(TEXT_PRIMARY)
                    .bg(BG_SELECT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(MUTED)
            },
        ));
        let close_lbl = "× ";
        let cw = UnicodeWidthStr::width(close_lbl) as u16;
        app.hit_map
            .term_close_btns
            .push((Rect::new(cx, chunks[0].y, cw, 1), t.id));
        cx = cx.saturating_add(cw + 1);
        spans.push(Span::styled(close_lbl, Style::default().fg(MUTED)));
        spans.push(Span::raw(" "));
    }
    let new_lbl = " + New Term ";
    let nw = UnicodeWidthStr::width(new_lbl) as u16;
    app.hit_map.term_new_btn = Some(Rect::new(cx, chunks[0].y, nw, 1));
    spans.push(Span::styled(
        new_lbl,
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    ));
    f.render_widget(Paragraph::new(Line::from(spans)), chunks[0]);

    let title = if focused {
        " Terminal (LIVE PTY — ^T/^] Chat · ^G Git · ^\\ cycle · Drag copy · Alt+M mouse) "
    } else {
        " Terminal [Click to focus · ^G Git · ^T/^] Chat · T full-screen shell] "
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style(focused))
        .title(Span::styled(title, title_style(focused)));
    let inner = block.inner(chunks[1]);
    app.hit_map.term_inner = Some(inner);
    f.render_widget(block, chunks[1]);

    if inner.height < 2 || inner.width < 8 {
        return;
    }

    match app
        .ptys
        .ensure_for_env(&env.id, &env.path, inner.height, inner.width)
    {
        Ok(pty) => {
            pty.resize_if_needed(inner.height, inner.width);
            if let Ok(parser) = pty.parser.lock() {
                let screen = parser.screen();
                let widget = Vt100ScreenWidget { screen };
                let cursor_pos = (!screen.hide_cursor() && screen.scrollback() == 0)
                    .then(|| screen.cursor_position());
                f.render_widget(widget, inner);
                if focused
                    && app.modal.is_none()
                    && let Some((row, col)) = cursor_pos
                {
                    let cx = inner.x + col.min(inner.width.saturating_sub(1));
                    let cy = inner.y + row.min(inner.height.saturating_sub(1));
                    f.set_cursor_position((cx, cy));
                }
            }
        }
        Err(err) => {
            let p = Paragraph::new(format!("Failed to open PTY: {err:#}"))
                .style(Style::default().fg(SUBTLE));
            f.render_widget(p, inner);
        }
    }
}

struct Vt100ScreenWidget<'a> {
    screen: &'a vt100::Screen,
}

impl Widget for Vt100ScreenWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let (rows, cols) = self.screen.size();
        let max_r = rows.min(area.height);
        let max_c = cols.min(area.width);

        for r in 0..max_r {
            for c in 0..max_c {
                let Some(cell) = self.screen.cell(r, c) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let dst = &mut buf[(area.x + c, area.y + r)];
                let contents = cell.contents();
                if contents.is_empty() {
                    dst.set_symbol(" ");
                } else {
                    dst.set_symbol(&contents);
                }

                let mut fg = map_vt_color(cell.fgcolor());
                let mut bg = map_vt_color(cell.bgcolor());
                if cell.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                    if fg == Color::Reset {
                        fg = Color::Black;
                    }
                    if bg == Color::Reset {
                        bg = Color::White;
                    }
                }

                let mut modif = Modifier::empty();
                if cell.bold() {
                    modif |= Modifier::BOLD;
                }
                if cell.italic() {
                    modif |= Modifier::ITALIC;
                }
                if cell.underline() {
                    modif |= Modifier::UNDERLINED;
                }

                dst.set_style(Style::default().fg(fg).bg(bg).add_modifier(modif));
            }
        }
    }
}

fn map_vt_color(c: vt100::Color) -> Color {
    match c {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(0) => Color::Black,
        vt100::Color::Idx(1) => Color::Red,
        vt100::Color::Idx(2) => Color::Green,
        vt100::Color::Idx(3) => Color::Yellow,
        vt100::Color::Idx(4) => Color::Blue,
        vt100::Color::Idx(5) => Color::Magenta,
        vt100::Color::Idx(6) => Color::Cyan,
        vt100::Color::Idx(7) => Color::Gray,
        vt100::Color::Idx(8) => MUTED,
        vt100::Color::Idx(9) => Color::LightRed,
        vt100::Color::Idx(10) => Color::LightGreen,
        vt100::Color::Idx(11) => Color::LightYellow,
        vt100::Color::Idx(12) => Color::LightBlue,
        vt100::Color::Idx(13) => Color::LightMagenta,
        vt100::Color::Idx(14) => Color::LightCyan,
        vt100::Color::Idx(15) => Color::White,
        vt100::Color::Idx(i) => Color::Indexed(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}
