# AnyProfile

[![GitHub Release](https://img.shields.io/github/v/release/D0bby999/anyprofile?style=flat-square&color=blue)](https://github.com/D0bby999/anyprofile/releases)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-green.svg?style=flat-square)](https://github.com/D0bby999/anyprofile/blob/master/LICENSE)
[![Platform: macOS & Windows](https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey?style=flat-square)](#install)
[![Language: Rust & TypeScript](https://img.shields.io/badge/stack-Rust%20%7C%20Tauri%20v2%20%7C%20React-cyan?style=flat-square)](#build)
[![Glama MCP Server](https://glama.ai/mcp/servers/D0bby999/anyprofile/badges/score.svg)](https://glama.ai/mcp/servers/D0bby999/anyprofile)

**AnyProfile** is a free, open-source **antidetect browser and multi-profile manager** for creators, marketers, and e-commerce teams on macOS and Windows. Each profile operates as an isolated browser identity with its own cookies, dedicated proxy relay, and consistent hardware fingerprint, allowing multiple TikTok, YouTube, Facebook, Shopee, or Amazon accounts to run side by side without session mixing or detection bans.

Status: beta. **macOS 13+ on Apple Silicon (M1 or newer; Intel Macs are not supported)**, and **Windows 10/11 x64**.

Website: [anytools.world/anyprofile](https://anytools.world/en/anyprofile)
([Tiếng Việt](https://anytools.world/vi/anyprofile)).

> **v2.2.1 Latest Release (Rust + Tauri v2):** AnyProfile Core (Web Antidetect + Local MCP) is **100% Free Forever (AGPL-3.0)**. **AnyProfile Pro** adds ultra-lightweight **Android 12.1 virtual phones & AnyAPK multi-instance** (~1 GiB/VM on Apple Metal GPU & Windows WHPX, tested up to 10 concurrent VMs on Windows), **Realtime MCP Engine** (`-75.6%` calls, `-42.3%` latency), and **Hive-Mind 0-Token AI Replay** - **$8/mo** or **$64/yr** in **Settings → Pro**.
>
> **Launch Offer (1 Month Pro Free):** Use code **`ANYPROFILE2`** at checkout to try your first month of **AnyProfile Pro** 100% free (first 500 claims, valid through Jan 31, 2027).

### What's New in v2.0.0
- **Ultra-Light Android 12.1 + Apple Metal GPU:** Run 5 3D Lords Mobile VMs simultaneously on a 16 GiB Mac in **~4.85 - 5.57 GiB RAM**, with automatic Apple Mission Control / Exposé window tiling (`[1, 2, 2]`), direct Google Play login (no manual GSF ID), and zero Bluetooth/ANR/lock-screen popups.
- **Realtime MCP Engine & Hive-Mind (0 Token AI):** Batched `vm_execute_chunk` cuts MCP calls by **75.6%** and total latency by **42.3%** with `<1.1 ms` emergency cancel (`vm_barge_in_cancel`). Compile repetitive flows once with `hivemind_compile_skill` and replay in parallel across VMs with **0 AI tokens** (`2.8s` for 2 VMs / 8 steps), slashing AI costs by **45% - 77%** (~$0.06/hr).
- **AnyBrowser + Vault (`vault:*`) & 1-Click APK Updates:** Automate browsers via `browser_execute_chunk` with hidden password/TOTP autofill (`vault:*`), automatic 10-minute idle headless cleanup, and 1-click APK updates in `ApkDrawer` that auto-sync open clones without losing logins.

[![Watch AnyProfile v2.0.0 Demo](https://anytools.world/apps/anyprofile-demo-poster.jpg?v=20261111)](https://youtu.be/SKpTa-DHfss)

*Watch the v2.0.0 walkthrough on [YouTube (EN)](https://youtu.be/SKpTa-DHfss) or [anytools.world/anyprofile](https://anytools.world/en/anyprofile#ap-demo) ([Tiếng Việt](https://anytools.world/vi/anyprofile#ap-demo)).*

## Why AnyProfile?

| Feature | AnyProfile | Commercial Antidetect Browsers (Multilogin, GoLogin, AdsPower, HideMyAcc) |
|---|---|---|
| **Cost** | **100% Free & Open Source (AGPL-3.0)** | $50 to $200+ monthly recurring subscriptions |
| **Profile Limits** | **Unlimited** local profiles | Tiered limits (e.g. 10, 50, 100 profiles paywalls) |
| **Data Privacy** | **100% Local SQLite storage** (cookies/secrets encrypted in Keychain) | Profiles, logins, and cookies stored on vendor's cloud |
| **Performance** | **Native Rust + Tauri v2 + Chromium** desktop performance | Heavy Electron wrappers or remote cloud browsers |
| **Proxy Security** | **Loopback proxy relay (`127.0.0.1`)** with fail-closed protection | Browser exposes credentials or requires third-party plugins |
| **AI Automation** | **Realtime MCP Engine + Hive-Mind 0-Token Replay** (Claude, Codex, Gemini) | Paid proprietary RPA bots or slow vision-only scripts |
| **Mobile Profiles** | **Android 12.1 VMs (~1 GiB/VM, Apple Metal GPU) & WHPX/LDPlayer** with proxy isolation | High per-profile mobile device surcharges |

## How it works

- **Engines:** AnyBrowser (default, macOS and Windows), the official upstream
  [Apostate](https://github.com/heretic-tech/apostate) v0.5.1 (optional, macOS and
  Windows), and [Fury](https://github.com/furyteamtop/fury-antidetect-browser)
  (macOS only). Each engine has its own verified releases and install directory.
  Choose Apostate in Settings → Browser engines or under Advanced when creating
  a profile; installing it does not change the AnyBrowser default. AnyBrowser's
  macOS fork (Chromium 156) is hosted, signed with the Developer ID team
  `25C8SNXS6Q` and notarized, beside its complete source. Its Windows build is
  still the pinned upstream Chromium 155 release, and is neither signed nor
  the project's own fork yet.
- **Identity:** a profile gets a persona of the computer's own operating system
  and its own random seed at creation, fixed for the profile's life. A profile
  opens only on the OS that created it: another OS's persona would render with
  this machine's fonts and GPU.
- **Network:** a profile's proxy is reached through a relay on `127.0.0.1`
  inside AnyProfile, so the browser never sees the proxy password. The
  timezone and languages come from the proxy's exit IP, and the app warns when
  the exit moves (country, timezone, an IPv6 exit elsewhere).
- **Buying proxies:** Proxies → Buy proxies lists providers that suit
  long-lived accounts and opens them in your default browser. Some are
  referral links; see `docs/privacy-and-terms.md`.
- **Mobile devices (AnyProfile Pro, beta):** separate Android devices, each with its
  own apps, data and proxy: a LineageOS virtual machine on macOS, an LDPlayer 9
  instance on Windows. A device reaches the internet only through its proxy
  (UDP and IPv6 are blocked), and AI agents can drive it over MCP. Apps can
  still tell it is a virtual machine or emulator. See `docs/mobile.md`;
  installing apps (no Google Play): `docs/mobile-apps.md`.
- **Data:** `~/Library/Application Support/AnyProfile` on macOS,
  `%APPDATA%\AnyProfile` on Windows, holds the SQLite database, the engines
  and one folder per profile.
- **Updates:** Settings → Version checks for a new release once a day and
  installs it after verifying its signature. See `docs/releasing.md`.

## Install

**macOS (Apple Silicon M1+ only; Intel Macs not supported, signed & Apple-notarized)** via Homebrew:

```sh
brew install --cask d0bby999/tap/anyprofile
```

**Windows (x64, Microsoft-signed)** via [Microsoft Store](https://apps.microsoft.com/detail/9NLSM4CH46LS) or `winget`:

```powershell
winget install 9NLSM4CH46LS
```

Or download directly from [the website](https://anytools.world/en/anyprofile)
or [Releases](https://github.com/D0bby999/anyprofile/releases/latest): `AnyProfile-macos-arm64.dmg` (open it,
drag AnyProfile onto Applications) or `AnyProfile-amd64-installer.exe`.

### Windows 11 Troubleshooting (SmartScreen & WHPX)
- **Windows SmartScreen on direct `.exe`:** Because each new release is freshly code-signed, Windows Defender SmartScreen may show "Windows protected your PC" until reputation builds. Click **More info -> Run anyway**, or install the Microsoft-signed package from the [Microsoft Store](https://apps.microsoft.com/detail/9NLSM4CH46LS).
- **Android VMs require WHPX (Windows Hypervisor Platform):** If Android VMs report that hardware virtualization is unavailable on Windows 11 Home/Pro, enable virtualization in BIOS/UEFI, open **Turn Windows features on or off**, check **Windows Hypervisor Platform**, and reboot (or run in elevated PowerShell: `Enable-WindowsOptionalFeature -Online -FeatureName HypervisorPlatform -NoRestart` then reboot). Full Windows details: `docs/windows.md`.

## Build

Requirements: Rust 2024 (stable toolchain), Node 22+, and Tauri CLI v2
(`cargo install tauri-cli --version "^2" --locked`). macOS 13+ on
Apple Silicon for the Mac app; Windows with NSIS for the Windows installer.

```sh
make build             # build/bin/AnyProfile.app
make build-windows     # on Windows: build/bin/AnyProfile-amd64-installer.exe
make dev               # live-reload development
make test              # Rust workspace tests, TypeScript check, Vitest
make lint              # cargo clippy -D warnings, TypeScript check
```

Signed builds, engine archives, certificates and measurement evidence live in
`artifacts/` inside the repository — never in `$HOME` or `/tmp`. That folder is
gitignored and holds a private key. See `docs/artifacts.md`.

## Help

Settings → Help → Copy diagnostics puts a report on the clipboard with the
app and OS versions and the end of the log, with e-mail and IP addresses,
proxy user names and secrets removed. Paste it into a GitHub issue.

What the app stores and sends, and the terms of use: `docs/privacy-and-terms.md`.

## Support the project

AnyProfile is free. If it saves you time, sponsor it on
[GitHub Sponsors](https://github.com/sponsors/D0bby999), donate by card through
[Stripe](https://donate.stripe.com/5kQaEW4es59c0Ey9reejK00), or use Settings → Support AnyProfile in the app.

## Security

AnyProfile is built to be handed to other people, so:

- **No secret on a command line, in the environment, in a log or in the
  database.** The fingerprint config and the cookie key reach the browser on
  inherited pipes. Proxy passwords, cookie keys and the other secrets are in
  one file encrypted with AES-GCM (`secrets.vault`), whose key lives in the
  macOS Keychain (never synchronized to iCloud) or Windows Credential Manager
  (never roamed). One item, read at launch: a new version asks for Keychain
  access once, not once per secret.
- **Cookies are encrypted with a per-profile key**, not the fixed key that
  `--use-mock-keychain` uses. A fingerprint of the key is kept beside the
  profile. If the key goes missing, the launch is refused rather than
  silently discarding every saved login.
- **No control port is open by default.** The DevTools port (full cookie
  access) opens only when you enable diagnostics for a profile's next launch.
  Even then it is loopback-only, never with `--remote-allow-origins`, and it
  turns itself off afterwards.
- **The local API is off by default.** When on, it listens on `127.0.0.1` only,
  needs a token kept in the Keychain, and refuses requests carrying an `Origin`
  header or a foreign `Host`, so web pages cannot reach it. A DevTools port
  opens only for a launch a script asks for. See `docs/local-api.md`.
- **AI agents over MCP.** With the local API on, Claude Code, Codex, Gemini
  CLI, OpenCode, Cursor, VS Code, Windsurf and other agents connect to
  `127.0.0.1:<port>/mcp` with the same token (Settings copies the setup for
  each), open profiles and work
  in their browsers. They go through the app's own DevTools pipe, so no port
  opens; pages are read in an isolated world and input events are real.
  Agents upload only files from the app's uploads folder, and follow recipes
  dropped into its recipes folder. See `docs/mcp.md`; starter scripts for
  Playwright, Puppeteer and Python are in `examples/`.
- **Extensions run only where you turn them on.** Each one is unpacked into
  the app's library and loaded with `--load-extension` in the profiles chosen.
- **Pinned supply chain.** The Fury core is pinned by SHA-256 of the archive
  and of the binary, plus Apple team ID `JKN8WHX7FS`, and downloaded only from
  a hard-coded GitHub Releases URL. `fury-shared` is pinned by commit, and Go,
  npm and Cargo use lockfiles. `make lint` runs `govulncheck` and `npm audit`.
- **Owner-only files.** The data directory is `0700` and the database `0600`.
  Browsing history and site storage rely on FileVault (BitLocker on Windows),
  and the app warns when it is off.
- **Fails closed.** If AnyProfile quits while a proxied browser is still
  running, that browser loses its network instead of falling back to your real
  IP.

Report a vulnerability privately via GitHub Security Advisories on this
repository. Please do not open a public issue for it.

`tools/bench/` holds developer measurement scripts. They use flags the app
never uses and are not part of the app bundle.

## Glama MCP Registry

Inspect the AnyProfile MCP server listing on [Glama](https://glama.ai/mcp/servers/D0bby999/anyprofile) to browse available tools, check quality scores, or test the server using [MCP Inspector](https://glama.ai/mcp/inspector).

<a href="https://glama.ai/mcp/servers/D0bby999/anyprofile">
  <img width="380" height="200" src="https://glama.ai/mcp/servers/D0bby999/anyprofile/badge" alt="AnyProfile MCP server" />
</a>

## License

AGPL-3.0-or-later. See `LICENSE` and `NOTICE`.
