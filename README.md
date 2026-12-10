# Captio

Desktop app for publishing posts to social networks (Tauri 2, Rust, TypeScript). An X account can be connected; posting is not there yet.

[Website](https://shevchenkcoigor.github.io/captio/) · [Privacy policy](docs/privacy.md)

Build: `./install.sh` (Node 26, Rust via rustup).

## Connecting Pinterest

Each user brings their own Pinterest app, which needs a business account. At [developers.pinterest.com/apps](https://developers.pinterest.com/apps/) create the app (for the privacy policy URL it asks for, you can give [the privacy policy page](https://shevchenkcoigor.github.io/captio/privacy.html)), request Trial access and add the redirect URI `http://localhost:8766/callback`. Enter its **App ID** and **App secret key** on the accounts page.

The secret key and the tokens are kept in the OS keychain. Disconnecting removes the tokens from this computer but does not revoke access at Pinterest. With Trial access, pins (posting is not there yet) will be visible only to their creator.

## Connecting X

Each user brings their own X app. At [console.x.com](https://console.x.com) open its user authentication settings: type **Native App**, permissions **Read and write**, callback URL `http://127.0.0.1:8765/callback`. Enter the OAuth 2.0 **Client ID** (not the secret) on the accounts page.

Tokens are kept in the OS keychain. X bills the owner of the app for API use; connecting reads the account name once.
