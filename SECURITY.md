# Security Policy

## Supported Versions

Security fixes are applied to the latest release on the `main` branch.

| Version | Supported |
| ------- | --------- |
| 0.1.x   | Yes       |

## Threat Model Notes

`kiro-code` is a local terminal application that:
- Spawns `kiro-cli acp` child processes in your active repository / worktree.
- Spawns interactive PTY shells (`$SHELL`) in your active worktree.
- Reads and atomically updates local configuration files (`~/.config/kiro-code/config.toml`, `~/.local/share/kiro-code/state.json`, and Kiro `mcp.json` files when explicitly toggled by the user).
- Runs local `git` commands in the selected repository/worktree.

`kiro-code` does **not** run a network server or send telemetry to external endpoints.

## Reporting a Vulnerability

If you discover a security vulnerability (for example: command injection in git/worktree/terminal invocations, unsafe path handling, or unintended privilege/permission auto-approval):

1. **Do not** open a public GitHub issue with exploit details.
2. Use GitHub's **Private Vulnerability Reporting** ("Security" → "Report a vulnerability") on this repository, or contact the maintainers directly.
3. Include reproduction steps, affected version/commit, and potential impact.

We aim to acknowledge reports within 72 hours and provide a fix or mitigation plan promptly.
