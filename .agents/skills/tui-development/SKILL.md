---
name: tui-development
description: Guide for modifying Ratatui UI panes, LayoutHitMap mouse regions, focus routing, theme tokens, and macOS-compatible keybindings in kiro-code. Use when adding or changing views, modals, shortcuts, or layout behavior.
---

# TUI Development in `kiro-code`

## Core Files
- `src/ui/mod.rs` — Root layout (`top_bar`, left `sidebar`, center `Chat`/`Git`/`Term`, right `inspector`, `toast`, `modals`, text selection overlay).
- `src/ui/theme.rs` — Shared color palette (`ACCENT`, `ACCENT_ALT`, `BG_MODAL`, `BG_SELECT`, `ERR`, `HAIRLINE`, `MUTED`, `OK`, `SUBTLE`, `TEXT_PRIMARY`, `WARN`) and `border_style` / `title_style` helpers.
- `src/ui/wrap.rs` — Unicode-aware line wrapping (`wrap_styled_lines`) and `render_vertical_scrollbar`.
- `src/app.rs` — `FocusArea`, `CenterTab`, `ModalState`, `LayoutHitMap`, `handle_key`, `handle_mouse`.

## Rules to Follow

1. **Always register mouse regions in `LayoutHitMap`:**
   - `app.hit_map.clear()` runs at the start of every `render_app()` frame.
   - Any new clickable tab, button, list, or divider MUST store its `Rect` (or split column) in `app.hit_map` during render and check it in `App::handle_mouse()`.
   - Measure display width with `unicode_width::UnicodeWidthStr::width()` (never `.len()`) so icons (`✻`, `⎇`, `▾`) and Cyrillic text align pixel-accurately.

2. **Respect `handle_key()` precedence in `src/app.rs`:**
   - `Alt+M` → Modal → `handle_center_tab_shortcut()` → Live PTY (`TermPane`) → Global `Ctrl+`/`Alt+` → Pending Permission Card → `Input` → Nav mode.
   - Never intercept standard shell keys (`Ctrl+C`, `Ctrl+D`, `Ctrl+B`, `Ctrl+A`, `Ctrl+E`, `Ctrl+R`) inside `TermPane` unless explicitly intended as a universal view-switching shortcut.

3. **macOS Terminal Compatibility:**
   - macOS Option (`Alt`) often emits Unicode symbols instead of `KeyModifiers::ALT`.
   - Every primary workflow must have a standard ASCII `Ctrl+` shortcut (like `Ctrl+G`, `Ctrl+T`, `Ctrl+]`, `Ctrl+\`). Keep `Alt+1/2/3` and `Ctrl+1/2/3` as convenience aliases.

4. **Keep Hints & Help in Sync:**
   - When adding or changing a shortcut, update:
     - Top bar / pane title hint (`top_bar.rs`, `git_view.rs`, `term_view.rs`)
     - Help modal (`ModalState::Help` in `src/ui/modals.rs`)
     - `README.md`

5. **Never Block Rendering:**
   - Rendering functions (`render_*`) must only read in-memory state from `App` and never spawn processes or perform disk I/O.
