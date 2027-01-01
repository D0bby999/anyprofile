# AnyProfile Agent & Architecture Guide

## Mandatory release gate

- Before creating or pushing a release tag, publishing binaries or deploying an update, follow [the release checklist](docs/release-checklist.md) on the exact integrated commit. Stop on any failure, skip, missing evidence or pending job. Never reuse results from another commit or bypass checks. Report the blocker instead.

- If cost or availability blocks Windows QA, use an authorized local Windows host or self-hosted runner with WHPX. Record the candidate SHA, VM counts and results. If no suitable host is available, report the missing checks and pause the release. Ask before provisioning paid resources.

- For Windows QA on AWS, use only `--profile cassau-aws`. Check the existing session first as described in the release checklist.

## Architecture

- Stack: Rust 2024 Workspace (`crates/storage-core`, `crates/native-bridge`, `crates/browser-engine`, `crates/browser-agent`, `crates/mobile-engine`, `crates/core-service`, `crates/api-server`, `crates/cli`, `crates/prop-seal`, `apps/desktop/src-tauri`) + Tauri v2 + React 19 / Vite 7 (`frontend/`).
- Legacy Go + Wails v2 source is preserved intact on git branch `legacy-wails-v2`.
- Keep `tools/anyprofile-view/main.swift` (macOS AppKit + Metal viewport), `tools/anyprofile-view-win` (Windows Rust viewport), `tools/fury-config` (Rust), and `pro/anyvmm` (Rust VMM) intact.
- Keep `crates/storage-core` schema (38 SQLite migrations, `schema_version`, WAL, `foreign_keys=ON`, `busy_timeout=5000`, `anyprofile_fold` UDF) and `secrets.vault` (AES-256-GCM, 12-byte nonce prefix, AAD `anyprofile-vault-v1`, base64 JSON `items`) 100% backward-compatible with existing user data.
- All frontend IPC goes through `frontend/src/api.ts` (typed via `frontend/src/api-methods.ts` and `frontend/src/api-types.ts`) over Tauri v2 `rpc` command and `plugin:event|listen`.
- Keep comments to a minimum: explain only non-obvious "why" (OS/sandbox constraint, security invariant, external contract quirk). Preserve SPDX license headers (`AGPL-3.0-or-later`).
- Never write sensitive PII or secrets into tracked files. Never use the em-dash (U+2014) in copy, docs, or comments.
