# Captio

Desktop app for publishing posts to social networks (Tauri 2, Rust, TypeScript). An X account can be connected; posting is not there yet.

Build: `./install.sh` (Node 26, Rust via rustup).

## Connecting X

Each user brings their own X app. At [console.x.com](https://console.x.com) open its user authentication settings: type **Native App**, permissions **Read and write**, callback URL `http://127.0.0.1:8765/callback`. Enter the OAuth 2.0 **Client ID** (not the secret) on the accounts page.

Tokens are kept in the OS keychain. X bills the owner of the app for API use; connecting reads the account name once.
