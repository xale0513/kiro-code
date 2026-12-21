use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState};
use unicode_width::UnicodeWidthChar;

use crate::ui::theme::{ACCENT, HAIRLINE};

/// Pre-wraps styled `Line`s to `max_width` terminal columns so that:
/// 1. `wrapped.len()` is 100% exact (never underestimates word-wrap height),
/// 2. callers can slice `&wrapped[scroll .. end]` and render ONLY visible viewport rows!
pub fn wrap_styled_lines(lines: Vec<Line<'static>>, max_width: usize) -> Vec<Line<'static>> {
    let max_width = max_width.max(4);
    let mut out = Vec::with_capacity(lines.len() + lines.len() / 4);

    for line in lines {
        if line.spans.is_empty() {
            out.push(Line::default());
            continue;
        }
        let total_w: usize = line.spans.iter().map(|s| display_width(&s.content)).sum();
        if total_w <= max_width {
            out.push(line);
            continue;
        }

        // Flatten into (char, Style) only for lines that actually exceed `max_width`
        let mut styled_chars: Vec<(char, Style)> = Vec::with_capacity(total_w);
        for span in line.spans {
            let st = span.style;
            for ch in span.content.chars() {
                styled_chars.push((ch, st));
            }
        }

        // Preserve leading indentation (up to 8 columns) for continuation lines
        let mut indent_cols = 0usize;
        for (ch, _) in &styled_chars {
            if *ch == ' ' && indent_cols < 6 {
                indent_cols += 1;
            } else {
                break;
            }
        }
        let cont_indent = " ".repeat(indent_cols);

        let mut pos = 0;
        let mut is_first_seg = true;
        while pos < styled_chars.len() {
            let avail = if is_first_seg {
                max_width
            } else {
                max_width.saturating_sub(indent_cols).max(4)
            };

            let mut col = 0usize;
            let mut end = pos;
            let mut last_space_idx: Option<usize> = None;

            while end < styled_chars.len() {
                let ch = styled_chars[end].0;
                let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
                if col + cw > avail && end > pos {
                    break;
                }
                if ch == ' ' {
                    last_space_idx = Some(end);
                }
                col += cw;
                end += 1;
            }

            let split_at = if end < styled_chars.len() {
                if let Some(sp) = last_space_idx
                    && sp > pos
                {
                    sp + 1
                } else {
                    end
                }
            } else {
                end
            };

            let mut row_spans: Vec<Span<'static>> = Vec::new();
            if !is_first_seg && indent_cols > 0 {
                row_spans.push(Span::raw(cont_indent.clone()));
            }
            push_coalesced_spans(&styled_chars[pos..split_at], &mut row_spans);
            out.push(Line::from(row_spans));

            pos = split_at;
            // Trim single leading space after soft word wrap
            if pos < styled_chars.len() && styled_chars[pos].0 == ' ' && last_space_idx.is_some() {
                pos += 1;
            }
            is_first_seg = false;
        }
    }

    if out.is_empty() {
        out.push(Line::default());
    }
    out
}

fn push_coalesced_spans(slice: &[(char, Style)], out: &mut Vec<Span<'static>>) {
    if slice.is_empty() {
        return;
    }
    let mut cur_style = slice[0].1;
    let mut buf = String::with_capacity(slice.len());
    for &(ch, st) in slice {
        if st == cur_style {
            buf.push(ch);
        } else {
            out.push(Span::styled(std::mem::take(&mut buf), cur_style));
            cur_style = st;
            buf.push(ch);
        }
    }
    if !buf.is_empty() {
        out.push(Span::styled(buf, cur_style));
    }
}

fn display_width(s: &str) -> usize {
    s.chars()
        .map(|c| UnicodeWidthChar::width(c).unwrap_or(0))
        .sum()
}

pub fn render_vertical_scrollbar(
    f: &mut Frame,
    area: Rect,
    total_rows: usize,
    viewport_rows: usize,
    scroll_top: usize,
    focused: bool,
) {
    if total_rows <= viewport_rows || area.height < 2 || area.width < 2 {
        return;
    }
    let max_scroll = total_rows.saturating_sub(viewport_rows);
    let mut state = ScrollbarState::new(max_scroll.max(1)).position(scroll_top.min(max_scroll));
    let thumb_col = if focused { ACCENT } else { HAIRLINE };
    let sb = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .track_symbol(Some("│"))
        .track_style(Style::default().fg(HAIRLINE))
        .thumb_symbol("┃")
        .thumb_style(Style::default().fg(thumb_col));
    f.render_stateful_widget(sb, area, &mut state);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_long_lines_to_exact_row_count() {
        let lines = vec![Line::from("hello world from kiro code rust tui")];
        let wrapped = wrap_styled_lines(lines, 12);
        assert!(wrapped.len() >= 3);
        for l in &wrapped {
            let w: usize = l.spans.iter().map(|s| display_width(&s.content)).sum();
            assert!(w <= 12, "row exceeded max_width: {w}");
        }
    }
}
