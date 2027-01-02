# AnyProfile

[![GitHub Release](https://img.shields.io/github/v/release/D0bby999/anyprofile?style=flat-square&color=blue)](https://github.com/D0bby999/anyprofile/releases)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-green.svg?style=flat-square)](https://github.com/D0bby999/anyprofile/blob/master/LICENSE)
[![Platform: macOS & Windows](https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey?style=flat-square)](#install)
[![Language: Rust & TypeScript](https://img.shields.io/badge/stack-Rust%20%7C%20Tauri%20v2%20%7C%20React-cyan?style=flat-square)](#build)
[![Glama MCP Server](https://glama.ai/mcp/servers/D0bby999/anyprofile/badges/score.svg)](https://glama.ai/mcp/servers/D0bby999/anyprofile)

**AnyProfile** is a free, open-source **antidetect browser and multi-profile manager** for creators, marketers, and e-commerce teams on macOS and Windows. Each profile operates as an isolated browser identity with its own cookies, dedicated proxy relay, and consistent hardware fingerprint, allowing multiple TikTok, YouTube, Facebook, Shopee, or Amazon accounts to run side by side without session mixing or detection bans.

Status: v2.2.1 stable release. **macOS 13+ on Apple Silicon (M1 or newer; Intel Macs are not supported)**, and **Windows 10/11 x64**.

Website: [anytools.world/anyprofile](https://anytools.world/en/anyprofile)
([Tiếng Việt](https://anytools.world/vi/anyprofile)).

> **v2.2.1 Latest Release (Rust + Tauri v2):** AnyProfile Core (Web Antidetect + Local MCP) is **100% Free Forever (AGPL-3.0)**. **AnyProfile Pro** adds ultra-lightweight **Android 12.1 virtual phones & AnyAPK multi-instance** (~1 GiB/VM on Apple Metal GPU & Windows WHPX, tested up to 10 concurrent VMs on Windows), **Realtime MCP Engine** (`-75.6%` calls, `-42.3%` latency), and **Hive-Mind 0-Token AI Replay** - **$8/mo** or **$64/yr** in **Settings → Pro**.
>
> **Launch Offer (1 Month Pro Free):** Use code **`ANYPROFILE2`** at checkout to try your first month of **AnyProfile Pro** 100% free (first 500 claims, valid through Jan 31, 2027).

### What's New in v2.2.1
- **Rust + Tauri v2 Native Rewrite:** Fast, low-overhead native desktop core replacing the legacy Go + Wails v2 runtime, with 100% backward-compatible SQLite database and AES-256-GCM `secrets.vault`.
- **Ultra-Light Android 12.1 VMs (Apple Metal GPU & Windows WHPX):** Run 5 concurrent 3D Lords Mobile VMs on a 16 GiB Mac in **~4.85 - 5.57 GiB RAM** and up to **10 concurrent VMs on Windows 11 WHPX**, with automatic window tiling, direct Google Play login (no manual GSF ID), and zero Bluetooth/ANR/lock-screen popups.
- **AnyAPK Multi-Instance & One-Click Updates:** Clone and run multiple isolated instances of any Android app with dedicated proxies, clean window focus controls, and 1-click APK updates in `ApkDrawer` that preserve logins.
- **Realtime MCP Engine & Hive-Mind (0-Token AI Replay):** Batched `vm_execute_chunk` cuts MCP calls by **75.6%** and latency by **42.3%** with `<1.1 ms` cancel (`vm_barge_in_cancel`). Compile repetitive flows with `hivemind_compile_skill` and replay across VMs with **0 AI tokens**, plus dynamic browser file-chooser upload support (`Page.setInterceptFileChooserDialog`) and vault-backed autofill (`vault:*`).
- **In-App Feedback & Opt-In Diagnostics:** Report bugs, request features, or ask questions directly from the sidebar or **Settings → Help & Feedback** with explicit opt-in system diagnostics.

## Interactive Product Tour

[![AnyProfile v2.2.1 Product Tour: Web Profiles, Android 12.1 VMs, AnyAPK Multi-Instance, and Proxy Vault](docs/media/product-tour.webp)](https://anytools.world/en/anyprofile)

<p align="center">
  <a href="https://anytools.world/en/anyprofile"><strong>Try the Interactive Tour</strong></a>
  &nbsp;&middot;&nbsp;
  <a href="https://youtu.be/SKpTa-DHfss">Video Walkthrough (YouTube EN)</a>
  &nbsp;&middot;&nbsp;
  <a href="https://youtube.com/shorts/V2w-nfJILEQ">9:16 Short</a>
  &nbsp;&middot;&nbsp;
  <a href="https://anytools.world/vi/anyprofile">Tiếng Việt</a>
</p>

<details>
<summary><strong>Step-by-step tour breakdown (01 Web · 02 Mobile · 03 APK Apps · 04 Proxies)</strong></summary>

| 01. Isolated Web Profiles | 02. Native Android 12.1 VMs (Pro) |
|---|---|
| ![Create isolated browser profiles with per-profile fingerprint, proxy, and auto-matched timezone](docs/media/tour-01-web.webp) | ![Run 5+ lightweight Android 12.1 VMs with Apple Metal GPU and Windows WHPX tiling, synchronizer, and macro tools](docs/media/tour-02-mobile.webp) |
| Create unlimited local Chromium profiles with seeded fingerprints, dedicated proxy relays, and automatic timezone/geo matching. | Launch lightweight Android 12.1 virtual phones (~1 GiB/VM) with grid tiling, input synchronizer, macro recorder, and live RAM headroom. |

| 03. AnyAPK Multi-Instance (Pro) | 04. Keychain-Encrypted Proxy Vault |
|---|---|
| ![Clone and manage multiple isolated Android app accounts inside ApkDrawer with per-account proxies](docs/media/tour-03-apk.webp) | ![Add and verify SOCKS5/HTTP proxies with live exit IP, timezone check, and OS Keychain encryption](docs/media/tour-04-proxies.webp) |
| Clone TikTok, games, or any Android APK into isolated accounts with per-account proxies and 1-click APK updates that keep logins intact. | Paste HTTP/SOCKS5 proxies, verify exit IP and timezone automatically, and keep credentials sealed in macOS Keychain or Windows Credential Manager. |

</details>

## Why AnyProfile?

| Feature | AnyProfile | Commercial Antidetect Browsers (Multilogin, GoLogin, AdsPower, HideMyAcc) |
|---|---|---|
| **Cost** | **100% Free & Open Source (AGPL-3.0)** | $50 to $200+ monthly recurring subscriptions |
| **Profile Limits** | **Unlimited** local profiles | Tiered limits (e.g. 10, 50, 100 profiles paywalls) |
| **Data Privacy** | **100% Local SQLite storage** (cookies/secrets encrypted in Keychain) | Profiles, logins, and cookies stored on vendor's cloud |
| **Performance** | **Native Rust + Tauri v2 + Chromium** desktop performance | Heavy Electron wrappers or remote cloud browsers |
| **Proxy Security** | **Loopback proxy relay (`127.0.0.1`)** with fail-closed protection | Browser exposes credentials or requires third-party plugins |
| **AI Automation** | **Realtime MCP Engine + Hive-Mind 0-Token Replay** (Claude, Codex, Gemini) | Paid proprietary RPA bots or slow vision-only scripts |
| **Mobile Profiles** | **Android 12.1 VMs (~1 GiB/VM, Apple Metal GPU & Windows WHPX)** + AnyAPK with proxy isolation | High per-profile mobile device surcharges |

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
- **Mobile devices & AnyAPK (AnyProfile Pro):** separate Android 12.1 virtual
  devices (~1 GiB/VM), each with its own apps, data, and fail-closed proxy:
  native Hypervisor.framework + Apple Metal GPU on Apple Silicon macOS and
  native WHPX on Windows 10/11. A device reaches the internet only through its
  proxy (UDP and IPv6 are blocked), supports direct Google Play sign-in and
  multi-instance APK cloning, and can be driven by mouse or AI agents over MCP.
  Apps can still tell it is a virtual machine. See `docs/mobile.md`.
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
`artifacts/` inside the repository, never in `$HOME` or `/tmp`. That folder is
gitignored and holds a private key. See `docs/artifacts.md`.

## Help

Use **Sidebar → Send feedback** (or **Settings → Help & Feedback**) to report a
bug or request a feature directly, or click **Copy diagnostics** to put a
redacted report (app/OS version and recent log tail with emails, IPs, proxy
usernames, and secrets stripped) on your clipboard for a GitHub issue.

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
- **Verified supply chain & signed releases.** macOS releases are Developer ID
  signed (`25C8SNXS6Q`) and Apple-notarized; Windows packages are signed and
  distributed through Microsoft Store (`9NLSM4CH46LS`) and GitHub Releases.
  Engine downloads are pinned by SHA-256 checksums, Cargo and npm use locked
  dependencies, and CI runs `cargo clippy -D warnings`, Rust/Vitest suites,
  and secret scanning.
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
