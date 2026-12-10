# Captio privacy policy

[About Captio](./)

Last updated: 10 December 2026

Captio is an open-source desktop app for publishing posts to social networks. It is developed at [github.com/shevchenkcoigor/captio](https://github.com/shevchenkcoigor/captio). This policy covers the app and the data it handles when you connect an account, including a Pinterest or X account.

## App purpose

Captio is a desktop app that lets you publish your own posts to your own social network accounts from your computer. For Pinterest, the purpose is to connect your account and create pins on your boards with images and text that you choose. Creating pins is not available yet: the current version only connects the account.

## Summary

Captio runs on your computer. It has no server of its own, and the developer does not receive, see or store any of your data. The app has no analytics, advertising or tracking.

## What the app handles

| Data | Why | Where it is kept |
|---|---|---|
| Your app's identifier (Pinterest App ID, X Client ID) | To sign you in with your own developer app | A settings file in the app's data folder and, with the tokens or secret key, the system keychain |
| Pinterest App secret key | Required by Pinterest to issue and renew tokens | System keychain |
| Access and refresh tokens | To act on your account without asking you to sign in each time | System keychain |
| Account user name | To show which account is connected | System keychain |

You sign in on the network's own page in your browser. Captio never receives your password.

## Pinterest

When you connect Pinterest, Captio asks for permission to read your account (`user_accounts:read`), your boards (`boards:read`) and your pins (`pins:read`), and to create pins (`pins:write`). The current version only reads your account user name; it does not yet read boards or pins, or create pins.

## X

When you connect X, Captio asks for permission to read your account and posts, to create posts, to upload media and to stay signed in (`tweet.read tweet.write users.read media.write offline.access`). The current version only reads your account name.

## Sharing

The app sends data only to the network you connect (Pinterest or X), over HTTPS, to sign you in and to carry out what you ask. That network handles the data under its own privacy policy. Nothing is sold or shared with anyone else.

## Keeping and deleting data

Data stays on your computer until you remove it.

- **Disconnect** in the app removes that account's tokens and stored user name. For X, the app also asks X to revoke the tokens. For Pinterest, access is not revoked on Pinterest's side: remove it in your Pinterest account settings. The App ID, Client ID and Pinterest secret key stay for the next sign-in.
- To remove everything, disconnect each account, delete the keychain entries of the `captio` service, and delete the app's data folder (`com.captio.desktop`). Uninstalling the app alone does not remove them.

## Changes

Changes to this policy are published in this file; its history is visible in the repository.

## Contact

Open an issue at [github.com/shevchenkcoigor/captio/issues](https://github.com/shevchenkcoigor/captio/issues). Issues are public, so do not include tokens, keys or other personal data.
