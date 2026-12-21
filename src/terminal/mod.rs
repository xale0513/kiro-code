pub mod pty;

use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use crossterm::cursor::Show;
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

pub fn emit_attention_bell(message: &str) {
    let clean: String = message
        .chars()
        .filter(|c| !c.is_control())
        .take(96)
        .collect();
    let mut out = io::stdout();
    // Standard OSC 9 notification + BEL (\x07), understood across modern terminal emulators.
    let _ = write!(out, "\x1b]9;kiro-code: {clean}\x07\x07");
    let _ = out.flush();
}

pub fn launch_external_terminal_cmd(
    cmd_template: &[String],
    cwd: &Path,
    branch: &str,
) -> Result<()> {
    if cmd_template.is_empty() {
        bail!(
            "No `terminal_cmd` configured in ~/.config/kiro-code/config.toml (use `[Term]` tab or `T` suspend shell)"
        );
    }
    let cwd_str = cwd.to_string_lossy();
    let rendered: Vec<String> = cmd_template
        .iter()
        .map(|arg| {
            arg.replace("{cwd}", &cwd_str)
                .replace("{branch}", branch)
        })
        .collect();
    let (program, args) = rendered
        .split_first()
        .context("empty `terminal_cmd` array")?;
    Command::new(program)
        .args(args)
        .current_dir(cwd)
        .spawn()
        .with_context(|| format!("failed to launch external terminal `{program}`"))?;
    Ok(())
}

/// Suspends the TUI cleanly, drops the user into an interactive `$SHELL` inside `cwd`,
/// and restores the TUI when the shell exits.
pub fn suspend_tui_for_shell(cwd: &Path) -> Result<()> {
    disable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, LeaveAlternateScreen, Show)?;

    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
    println!(
        "\x1b[1;36m[kiro-code]\x1b[0m Interactive shell in \x1b[1m{}\x1b[0m (type `exit` or Ctrl+D to return)",
        cwd.display()
    );
    let _ = Command::new(&shell).current_dir(cwd).status();

    execute!(stdout, EnterAlternateScreen)?;
    enable_raw_mode()?;
    Ok(())
}

/// Copies `text` to the system clipboard using OSC 52 (for modern terminals / SSH)
/// and the native OS clipboard utility (`pbcopy` on macOS, `wl-copy`/`xclip`/`xsel` on Linux).
pub fn copy_to_clipboard(text: &str) -> Result<()> {
    // 1. Emit OSC 52 so Ghostty, iTerm2, cmux, WezTerm, Kitty, Alacritty, and SSH sessions receive it.
    let encoded = base64_encode(text.as_bytes());
    let mut out = io::stdout();
    let _ = write!(out, "\x1b]52;c;{encoded}\x07");
    let _ = out.flush();

    // 2. Also populate the local OS clipboard synchronously.
    #[cfg(target_os = "macos")]
    let candidates: &[(&str, &[&str])] = &[("pbcopy", &[])];
    #[cfg(not(target_os = "macos"))]
    let candidates: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];

    for (bin, args) in candidates {
        if let Ok(mut child) = Command::new(bin)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            if let Ok(status) = child.wait()
                && status.success()
            {
                return Ok(());
            }
        }
    }

    Ok(())
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
