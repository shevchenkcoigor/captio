# CLAUDE.md

Captio is a desktop app (Tauri 2, Rust core + React UI in `app/`) for publishing posts to social networks. X comes first, then Pinterest, Facebook, Instagram, Threads and TikTok. The tooling follows `stock-uploader`. Git delivery and Rust/Tauri/TypeScript CI rules come from the user's global rules; this file only adds what differs.

## Commands

```bash
./install.sh                       # build the desktop app (host OS only)
cd app && npm run tauri -- dev     # run in dev mode
cd app && npm run lint && npm test && npm run build   # frontend checks
cd app && npm run fix              # automatic fixes, before each commit
cd app/src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cd app/e2e && npm run build:app && npm test           # window tests
```

Enable the hooks once per clone: `git config core.hooksPath .githooks`. A fresh worktree needs `npm ci && npm run build` in `app` before cargo (Tauri embeds `app/dist/`).

## Architecture

Logic goes in `app/src-tauri/src/core/` (no Tauri types). `*_cmd.rs` stay thin. React pages in `app/src/pages/` only render state and invoke commands; `app/src/lib/api.ts` matches the Rust commands.

`core/` receives everything external (secrets, browser, API endpoints, and the clock when a test depends on it) as a parameter or trait; real implementations are chosen in the command layer. Add a trait only when a test or a second implementation needs it.

## Rules

- **New code is written by the subagents in `.claude/agents/`** (`rust-dev`, `ts-dev`, `build-dev`), and `reviewer` runs before a commit. This is a standing request to spawn them. They do not commit or push. Documentation-only changes need no agent.
- A change to what the window shows or does adds or updates a case in `app/e2e/specs` in the same PR.
- Nothing is published, and no paid API is called, unless the user asks for it. Tests use fakes.
- Tokens and secrets stay in the OS keychain, never in the repository (it is public), logs or the frontend.
- UI strings are in Russian.
- `main` takes pull requests through a merge queue with one required check, `CI gate`: use `gh pr merge --auto` (without `--merge`). A new CI job must be added to the `needs` of `CI gate`.
- Releases have no in-app updater yet (no signing key).
