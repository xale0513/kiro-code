---
name: release-and-qa
description: Pre-commit, PR, and release verification checklist for kiro-code. Use before finishing a feature, opening a pull request, or tagging a release.
---

# QA & Release Checklist for `kiro-code`

Run these checks before considering a task or PR complete:

## 1. Automated Rust Checks
```bash
cargo fmt --check
cargo clippy --all-targets
cargo test
```
All tests must pass and there should be no new compiler or clippy warnings.

## 2. Non-Interactive Smoke Test
```bash
cargo run -- --check-env .
```
Verify valid JSON output containing `mainRepoRoot`, `activeWorktree`, `worktrees`, and `catalog`.

## 3. Privacy & Cleanliness Audit
Ensure no personal paths, private repo names, or secrets were introduced in code, tests, or docs:
```bash
git diff | grep -E "(/Users/|/home/|BEGIN PRIVATE KEY|sk-)" || true
```

## 4. Documentation Sync
- If shortcuts or slash commands changed: verify `src/ui/modals.rs` (`ModalState::Help`), `README.md`, and `AGENTS.md` are updated.
- For user-visible changes: add an entry under `[Unreleased]` in `CHANGELOG.md`.
- For releases: bump `version` in `Cargo.toml`, move `[Unreleased]` items into `[X.Y.Z] - YYYY-MM-DD` in `CHANGELOG.md`, and verify `cargo build --release`.
