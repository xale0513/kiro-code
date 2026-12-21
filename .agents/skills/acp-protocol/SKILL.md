---
name: acp-protocol
description: Guide for working on kiro-cli acp (v3 and legacy v2) JSON-RPC transport, notification mapping, session actors, and permission handling in kiro-code. Use when debugging or extending ACP integration.
---

# ACP Protocol Integration in `kiro-code`

## Core Files
- `src/acp/transport.rs` — Spawns `kiro-cli acp` child process, manages NDJSON stdin/stdout framing and clean process-group shutdown.
- `src/acp/client.rs` — JSON-RPC handshake (`initialize`, `session/new`, `session/load`, `session/list`, `session/prompt`, `session/cancel`, mode/config switches).
- `src/acp/mapper.rs` — Maps raw JSON-RPC notifications (`session/update`, permission requests, usage/credits metadata) into typed `SessionEvent` variants.
- `src/session/actor.rs` — Per-tab async actor bridging `App` commands and `AcpClient` events (`RoutedSessionEvent`).
- `src/session/manager.rs` — Multi-tab session registry per environment (`env_id`), lazy hydration on startup.
- `src/session/state.rs` — Transcript (`Vec<ChatItem>`), tool call cards, inline diffs, pending permissions, scroll state.

## Rules to Follow

1. **Support Both `v3` and `v2` Payloads:**
   - `kiro-cli acp` defaults to `v3`, with `--engine v2` fallback.
   - Keep `src/acp/mapper.rs` tolerant of missing optional fields and schema variations between versions.
   - Whenever fixing a parsing bug or supporting a new ACP event, add a unit test in `src/acp/mapper.rs` using anonymized sample JSON payloads.

2. **Permission Requests Must Never Deadlock:**
   - Incoming `PermissionRequest` events are queued in `SessionState::pending_permissions`.
   - Always ensure `AllowOnce`, `AllowAlways`, and `Deny` send a valid JSON-RPC response back to the waiting actor even if the user switched tabs or environments.

3. **Lazy Startup & Clean Teardown:**
   - Never eagerly spawn `kiro-cli acp` for inactive environments during `App::new()`.
   - Always terminate child process groups when stopping a session, removing a worktree, or quitting (`Ctrl+Q`).

4. **Atomic MCP Config Edits:**
   - `src/kiro_fs/mcp.rs` edits `mcp.json` using `serde_json` with `preserve_order`.
   - Always preserve unknown fields and write via temp file + atomic rename. Keep `atomic_toggle_preserves_other_fields` passing.
