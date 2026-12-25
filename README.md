# Foyer

**Foyer by Asmit Labs** is a small Windows app that shows the movies and TV shows in your Google Drive and plays them in full quality in mpv, or any player you choose.

## Use it

1. Download `foyer.exe` from the latest release and run it.
2. Click **Sign in with Google**. Your browser opens once; Foyer then keeps you signed in.
3. Pick a folder as your library (right-click a folder, **Use as a library**), or open folders shared with you.
4. Double-click a film. It opens in mpv. Right-click for other players (MPC-HC, VLC, PotPlayer, or any `.exe` you set at the bottom).

You need a player. mpv is the default: `winget install mpv`.

Windows SmartScreen may warn about the unsigned download. Choose **More info**, then **Run anyway**. Google also shows an "unverified app" screen on first sign-in, because Foyer is a small independent app. Choose **Advanced**, then **Go to Foyer**.

## Sharing

Use Google Drive's own **Share** button on a folder and add a friend's Google account as a viewer. They sign in to Foyer and the folder appears under **Shared with you**. They watch with their own Google login, straight from Drive.

## How it works

- Foyer signs in with Google (OAuth, PKCE) and reads Drive with the read-only permission. It never writes, uploads or deletes.
- A small server on `127.0.0.1` gives the player a normal URL and adds your Google login to each request, so seeking works and quality is untouched. It only answers requests that carry a secret random path, so web pages cannot use it.
- Sign-in tokens are kept in Windows Credential Manager. Settings are in `%APPDATA%\foyer\config.json`.
- Nothing goes through any server of ours. Find subtitles asks OpenSubtitles (and SubDL as the fallback) only when you use it.

## Limits

- Google allows up to 100 people to use an unverified app. Going beyond that needs Google's verification process.
- Heavy repeated streaming of one file can hit Google's per-file download limit for a while.

## Build

`cargo build --release` on Windows. Sign-in needs a Google OAuth client for desktop apps, passed at build time as `FOYER_GOOGLE_CLIENT_ID` and `FOYER_GOOGLE_CLIENT_SECRET`. A desktop client secret is not confidential, but it is kept out of the source and injected by the release workflow.

## Project automation

- **CI** (`ci.yml`): unit tests and a release build on every push and pull request.
- **Release** (`release.yml`): push a tag like `v0.2.0` and GitHub Actions tests, builds and publishes `foyer.exe` with a checksum. The website's download button always points at the latest release.
- **Website** (`site.yml`): every change to `docs/` is published to Cloudflare Pages at https://foyer.asmitlabs.com. It needs the repository secrets `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`.

## Credits

Interface font: Space Grotesk, SIL Open Font License 1.1 (`assets/OFL-SpaceGrotesk.txt`). Foyer plays video with [mpv](https://mpv.io) (libmpv), which is free software under the GPL, so Foyer is licensed under the **GNU General Public License v3.0 or later**. See `LICENSE` and `THIRD-PARTY-NOTICES.md`. Copyright (C) 2026 Asmit Labs.
