# Changelog

The notes of each release tag are shown in the app's update prompt; this file
keeps them together.

## 2.2.1

- Manage APK accounts and their proxies in the APK tab and see which app is running on the host.
- Verify Android app focus before reporting a successful launch. Avoid relaunching the foreground app.
- Allow cancellation while Windows VMs start, queue boots on smaller Macs and defer memory reclamation during Android startup.
- Align Pro sign-in, session refresh and device management with the server API.

## 2.2.0

- Mobile Studio previews running Android devices and opens the existing viewer.
- Mobile startup now queues under memory pressure. Stop cancels queued devices.
- Hive-Mind can run a mobile skill on selected device IDs with per-device results.
- Experimental opt-in Android UI reader, with isolated UIAutomator dumps as fallback. See [mobile automation](docs/mobile-automation.md).
- On memory-constrained hosts, cold-starting many devices may time out. Start smaller groups and check device status before retrying.

## 2.0.3 (2026-12-27)

- **Multi-agent isolation & concurrency**: Scoped `browser_execute_chunk` and `browser_barge_in_cancel` cancellations per canonical `profileID:tabID` with ownership checks, added re-entrant `Browser.LockForeground` across `fill_form` and contiguous interactive chunk steps, eliminated the `open_tab` tab-claim race (`OpenBlankTab -> claimTab -> Navigate`), and deduplicated target aliases in `browser_hivemind_run` and `hivemind_run_skill`.
- **Browser security & guardrails**: Enforced `?origins=` across `browser_execute_chunk`, `browser_hivemind_run`, `open_tab`, `navigate` (including `back`/`forward`/redirects), and blocked unsafe schemes (`file://`, `data:`, `javascript:`, `view-source:`). Hardened `vault:*` site matching with eTLD+1 `registrableSiteLabel` to prevent subdomain phishing, passed real tab URLs to `resolveSecretText`, redacted non-vault `type` text in the realtime ledger, and enforced `human_takeover` handoff guards on HTTP `/v1/act`, `flow_run`, `browser_execute_chunk`, and `browser_hivemind_run`.
- **Browser core & headless UX**: Serialized CDP `attach` with `attachMu` and rollback detach on enable failure, made `activate` respect `ctx.Done()` during barge-in, fixed OOPIF file chooser handling and stale ref checks in `upload_file`, and expanded `ensureHeadlessMinWindow` to rescue `0x0` and secondary headless windows.
- **Mobile, APK & Realtime Engine**: Enforced lease, handoff, timeout, and audit logging across all `vm_*` and `hivemind_*` MCP tools and `/v1/mobile/{id}/stream` WebSocket (returning `404` for unknown VM IDs and adding 5s write deadlines). Added `RemoveSession` cleanup on close/reset/trash/purge, pumped live `Ring` frames to WebSocket subscribers, moved fallback realtime DB out of `/tmp` (`0700`), added per-step Hive-Mind receipts with `PruneAndCompile`, fixed `Actuator` cancel isolation/timeouts/clamping, and fixed `apk_afk`, `apk_portal`, `apk_rotate` (per-account), `resolveAPKAccountFiltered`, `double_tap` fallback, and `vault:*`/secret handling in `device_batch`/`apk_batch`.

## 2.0.2 (2026-12-25)

- Added in-modal version updater inside the What's New dialog: check for updates directly in the modal and seamlessly switch to the download, progress, install, and restart flow when a newer version is available.
- **Web (Profiles)**: Guarded launch actions with `engineReady`, pruned stale selections on filter changes, added per-profile busy mutex and bulk busy locks, added keyboard sorting (`Enter`/`Space`), prevented narrow-width status/badge clipping (`Port 9333 open`), fixed `starting` state label in the drawer, added `Focus` button for running profiles, serialized drawer updates, added free-edit batch count input (`2..100`), and surfaced proxy load errors with rollback on reorder failures.
- **Mobile (AnyMobile)**: Added per-device busy tracking and strict bulk action state filters, blocked trashing running devices with confirmation dialogs, prompted before starting devices with failed proxies, disabled `Compact Disk` / `Trash` while running, preserved Landscape orientation and `auto` rotation mode across presets, guarded identity regeneration for any previously opened device, synced `MobileSyncStatus` on mount, added double-click open and tags on Cards view, and improved proxy error recovery (`Retry`/`Direct`).
- **APK (AnyAPK)**: Fixed Store-only app install routing (`STORE_ONLY_PACKAGES`) in Step 2 of New APK, added `ProxySelect`, `Cancel` during submit, and drag-and-drop onto the APK dropzone; added per-package/per-account busy locks, confirmation dialogs for `Remove`, `Stop host`, and `Delete account` (disabled while running), identity-change confirmations, account error surfacing, and guarded Store baseline syncing; updated Dark mode contrast, compact Cards thumbs, and responsive narrow-width proxy labels.

## 2.0.1 (2026-12-24)

- Added **AnyHome** (`com.anyprofile.home`), a lightweight 20 KB Android 12 home launcher embedded in AnyMobile: removes the AOSP Search bar, surfaces Google Play Store and Aurora Store first, automatically shows newly installed apps on the main home screen, and routes Play Store directly to Google Sign-In when signed out (skipping the first-launch "Cancel updates" screen) while keeping Launcher3 enabled for Android 12 Gestures and Recents.
- Eliminated AnyMobile first-boot home flash and window size jump by baking home layout state into shared base disks, holding the viewport until first-time home setup completes, and aligning initial Expose slot height with the Metal viewer cap.
- Fixed foreground apps (TikTok, Play Store, games) exiting unexpectedly to the Home screen (`ChimeraModuleLdr` SIGKILL): `PrepareGMSBase` now warms `GmsCore`/`Phonesky` and `app_chimera/current_config.fb` online over `VirtWifi` before scrubbing device identity, and `applyCloneReinit` preserves `app_chimera` instead of wiping GMS data.
- Improved dynamic APK window sizing: a single open APK window now fills the centered work area instead of staying small, scales down into a clean grid only when 2+ windows are open, and automatically expands remaining windows when others close.
- Improved APK update UX and multi-account performance: added one-click headless Store/in-app update flow with automatic Android Lite sync, extended bloat trimming to cloned APK accounts, and disabled guest blur/animations/bg-dexopt in automation and APK modes.

## 2.0.0 (2026-12-23)

- Added built-in Media Downloader across the desktop app (**Media** tab), MCP (`download_media`), and CLI (`anyprofile-cli download <url>`) supporting YouTube, Shorts, TikTok, Instagram, X, Vimeo, and 1,000+ `yt-dlp` sites.
- Reuses the selected browser profile's live cookies (exported to a temporary `0600` Netscape file and removed after each download), User-Agent, and per-profile proxy via a local relay without exposing proxy credentials in process arguments.
- Added automatic managed `yt-dlp` binary installation into AnyProfile's tools folder when `yt-dlp` is not already installed on the host, plus one-click folder selection, format presets (`MP4`, `Best`, `Audio MP3`), and Reveal-in-Finder history in the desktop UI.
- Switched default AnyMobile image to **AnyAndroid 12.1** (`a12-20261222`, arm64 and x86_64) paired with **MindTheGapps 12.1.0** and embedded **Mesa 25.0.7 `gfxstream` Vulkan 1.4 HAL** (`vulkan.ranchu.so`, auto-baked into `vendor_a` on first setup) so fresh devices get both native **Apple Metal / Windows WHPX hardware GPU acceleration** (`drm_minigbm` HWC, Vulkan 1.4 ANGLE, 128 MB multifile shader cache, GPU spoofing, balloon RAM) and direct Google Play Sign-In without manual GSF ID registration, while preserving existing Android 17 (`16968706`) devices and MindTheGapps 16.0 compatibility.
- Upgraded `anymobile-avo` runtime to `2.0.0`: added Cuttlefish `DeviceConfig` vsock server (`6800`), Android 12.x `drm_minigbm` HWC + Metal/WHPX `gfxstream` activation once `.metal_vulkan` is baked (with automatic 2D fallback during initial setup), 3072 MiB minimum RAM guard for Android 12.x, clean lockscreen (`androidboot.serialconsole=0` by default), natural behavioral sensor micro-jitter (`accelerometer`/`gyroscope`/`magnetic`/thermal), Wi-Fi MAC (`wlan0`), identity preservation (`cutf_cvm`/`cutf`), sparse `.img` extraction saving ~12 GiB disk on install, and API 33 guard for per-app locale commands.
- Hardened Play Protect UX: labels GMS `cache.pb` results accurately as provisional, keeps GSF Android ID copy/registration visible, adds a non-destructive **Clear Play Store cache (keeps GSF ID)** action directly in the Mobile drawer, and warns clearly before regenerating device identity.
- Added Compatibility Center, Guest Security Probe, and Physical Android Controller support in `internal/mobile/`.
- Hardened desktop release QA and runtime quality: added deterministic `--smoke-test` / `--screenshot` verification (`WKWebView.takeSnapshotWithConfiguration:`), fixed single-row `.pagehead` alignment on **Mobile** and **Media** tabs, and ensured `GET /v1/profiles` always serializes empty lists as `[]` instead of `null`.

## 1.2.2 (2026-11-26)

- Fixed macOS Space switching and Chrome window flicker during Agent mode open/close/automation: switched macOS Agent mode back to `--headless=new` (zero OS `NSWindow`, zero Dock icon, zero WindowServer Space jumps) while automatically injecting realistic screen `--window-size` and macOS Retina `--force-device-scale-factor=2` alongside AnyBrowser's full fingerprint patches.

## 1.2.1 (2026-11-26)

- Upgraded macOS Agent Mode to **Stealth Hidden Headful** Chrome: runs real headful Chromium (no `--headless=new`, preserving real Metal GPU, Retina DPR, window/screen geometry, and codecs against anti-bot/fingerprint checks) hidden at the macOS OS layer (`[NSRunningApplication hide]`) with a background `keepHidden` / `Behind` guard so AI agents never steal screen focus.
- Added instant `0ms` `Agent ↔ Normal` mode switching on macOS without restarting Chromium: clicking **Open** or **Focus** on a hidden Agent profile unhides it immediately with all tabs, forms, and uploads intact, and `StartAgent` hides a running Normal profile in place.

## 1.2.0 (2026-11-26)

- Added MuMu-class window management for AnyMobile and APK: bundled `anyprofile-view` inside `AnyProfile.app` with a live `view.sock` IPC channel for zero-flicker 1-frame tiling (`set-frame`), overlap-free left-to-right slot placement, live `set-title` switching for standalone APKs, Focus Audio auto-muting for background phones, and macOS global hotkeys (`⌘⇧A` tile, `⌘⇧M` mute all, `⌘⇧B` boss hide/show).
- Added Smart Resource Governor for Mobile and APK: real-time host RAM/CPU telemetry bar with safe extra-VM recommendations, Multi-instance Eco Mode (`30/10 FPS` cap, `3 GB` RAM / `3 vCPU` ceiling), macOS window-occlusion FPS throttling (`fps 1` when covered), and smart staggered bulk boot.
- Added instant APFS Golden Master cloning (`< 1s` copy-on-write with fresh Model/Serial/IMEI/MAC and first-boot Android ID / SSAID / Google IDs reset), Compact Disk (`pm trim-caches` + `sm fstrim` when running, APFS `F_PUNCHHOLE` when stopped), 1-click Fix Play Protect (Google Services reset keeping installed apps), and per-APK Clear Cache / Reset Data / Stop Host controls.
- Added live Proxy & Country status badges (`[🇩🇪 DE ●]`, turning red automatically on proxy failure) on `anyprofile-view` titlebars and direct Master-Window Synchronizer input forwarding over `control.sock` with anti-detect jitter (`50–250ms` delay and per-gesture coordinate offset).
- Fixed REST API `POST /v1/profiles/{id}/start` defaulting to `normal` mode: both REST API and MCP now default to headless `agent` mode (`--headless=new`) so AI agents never steal screen focus while you work (pass `mode: "normal"` or `headless: false` explicitly to open a visible window).

## 1.1.1 (2026-11-26)

- Pinned newly downloaded AnyMobile apps onto the first home screen (next to Play Store and Aurora Store) instead of Android Launcher3's second page, while preserving manually dragged icons.
- Fixed AnyMobile Play Protect certification mismatches: aligned `ro.build.id`, `ro.build.version.incremental`, and partition `ro.product.*` properties with the active hardware profile on legacy-aliased devices, and set release build properties (`release-keys`, `user`, `green` verified boot) for GMS checkin.

## 1.1.0 (2026-11-25)

- Upgraded AnyBrowser on macOS to `0.5.1.159` (Chromium `159.0.8154.34`) while preserving existing macOS `v10` Keychain cookies across custom `--user-data-dir` profiles (disabling `KeychainKeyProviderUserDataDirProtection` so upgrades keep all logins intact and CookieGuard restores previously affected profiles).
- Enabled Mac laptop camera and microphone access across AnyProfile, AnyBrowser, and AnyMobile (AVO `1.0.3` with live host camera passthrough).
- Added Normal and Agent browser launch modes with Mode badge, hover explanation, background-only focus isolation, and one-click takeover preserving open tabs.

## 1.0.8 (2026-11-25)

- Upgraded AnyBrowser on macOS to `0.5.1.159` (Chromium `159.0.8154.34`).
- Enabled Mac laptop camera and microphone access across AnyProfile, AnyBrowser, and AnyMobile (AVO `1.0.3` with live host camera passthrough) for verification flows.
- Added two browser launch modes (**Normal** and **Agent**): Agent mode runs headless so only AI agents can operate the browser, displays a Mode badge with hover explanation in the profiles table, and switches cleanly to Normal mode with tabs preserved when clicking **Bring window to front** or **Open**.
- Isolated Agent-mode browsers from stealing screen focus: kept headless processes background-only on macOS, excluded Agent-mode profiles from `Arrange windows` and `⌘1…⌘9` shortcuts, and prevented closing the last headless tab from activating AnyProfile.

## 1.0.7 (2026-11-25)

- Randomized Mobile and APK device identities across the full installed AVO hardware catalog while avoiding models already used by existing devices, fixing repeated Galaxy S24 Ultra assignments.
- Changed default automatic Web profile snapshot retention from 5 to 1 per profile, immediately pruned excess and orphan `.apsnap` files when lowering `Keep`, and added background pruning on startup.
- Stopped caching Store-downloaded `.apk`/`.apks` bundles in `mobile/apks/` after install, added full disk usage breakdown (`Profiles`, `Snapshots`, `Mobile devices`, `Browsers & Android runtime`, `Cached APK installers`, `Staged uploads`, `Logs`, `Total`) plus safe cache and uploads cleanup in Settings → Storage.
- Added automatic retention for old trace logs and unreferenced cookie-jar backups, trimmed per-profile cookie backups from 10 to 3, and raised the minimum free disk requirement for new Mobile devices from 3 GB to 6 GB.

## 1.0.6 (2026-11-24)

- Added live download, install, and launch progress (`apk:progress`, showing MB downloaded, percentage, and current phase) in the New APK dialog.
- Upgraded Popular apps to adapt by proxy region (Global/US/EU, VN, JP/TW/TH) with verified official Google Play app logos for both Popular apps and live Search results.
- Polished APK UX: routed TikTok (`com.zhiliaoapp.musically`) directly to Aurora Store so all 16 dynamic feature splits install cleanly without an error flash, aligned APK host identity before boot to skip redundant reboots, auto-dismissed the Aurora Store banner after import, disabled macOS autocorrect popups in the APK search box, and fixed ellipsis truncation in the APK table.

## 1.0.5 (2026-11-24)

- Added one-click direct APK and split-APK (`.apks`) download, installation, and auto-launch through the selected proxy (`Download & open`) without needing to open Aurora Store manually, with Aurora Store kept as a clean fallback (and fixed Aurora Store's uninitialized deep-link crash).
- Fixed deleted APK apps reappearing when adding a new app: `DeleteAPK` now resumes paused APK hosts to uninstall immediately, queues pending uninstalls when the host is stopped to flush on next boot, and takes a post-boot baseline when syncing from Store.

## 1.0.4 (2026-11-24)

- Moved Proxy selection to Step 1 of the New APK dialog so users pick their region/proxy before searching Google Play, pasting an `.apk` URL, or installing a local package.
- Scoped live Google Play APK search (`SearchAPKStore`) to the selected proxy's tunnel and exit country (`gl=<country>`), prioritizing regional Play Store results over local fallbacks.

## 1.0.3 (2026-11-23)

- Added country flag badges for proxies across all tables (Web profiles, Proxies, Mobile devices, APK apps, and Profile sessions) as well as the proxy selector dropdown.

## 1.0.2 (2026-11-23)

- Redesigned New APK into a unified 2-step dialog with live Google Play app search dropdown (including local popular app merge and regional locale support), smart HTTPS `.apk` URL paste, clean local-file dropzone, and consistent proxy/device configuration across all sources.
- Fixed APK table layout and dark-mode contrast: kept proxy pills on a single truncated line without overlapping package IDs, widened the Orientation column so `Landscape` never clips, and improved muted text contrast.
- Improved New mobile device dialog: surfaced the Proxy selector directly in the main form (instead of inside Advanced) and replaced the plain text summary with a 3-cell hardware spec strip (`CPU · RAM`, `Screen frame`, `Google Play`).

## 1.0.1 (2026-11-23)

- Expanded Mobile VM internal storage to 32 GB sparse (`userdata.img`), fixing insufficient storage errors when installing large apps such as TikTok, and fixed sparse disk size reporting on macOS.
- Added unified New APK dialog: deep-link directly to apps in Aurora Store with quick-pick popular apps, proxy selection, and automatic sync of newly installed apps into the APK list, plus direct HTTPS APK download and import from running Mobile devices.

## 1.0.0 (2026-11-22)

- First 1.0.0 release.
- Compacted Mobile device cards into a balanced 2-column grid at default window widths.
- Fixed Settings → AnyProfile Pro layout: aligned `Sign out` header action, formatted pack release notes as readable bullets with inline code tags, hid `Manage subscription` for non-Stripe keys, and badged `this computer` in Devices.

## 0.2.12 (2026-11-22)

- Added standalone APK runner with per-APK proxy, hardware fingerprint, and drawer UI, plus mobile and standalone APK MCP tools.
- Added mobile viewer app-mode, display wake, live vnet proxy swap, and visible proxy display on Mobile cards.
- Prevented MCP browser tabs and occluded Fury windows from stealing focus, and added opt-in headless profile launch.
- Added pricing labels on Pro purchase buttons and direct Stripe Billing Portal access for Google-signed-in Pro accounts.

## 0.2.11 (2026-11-21)

- Fixed an issue on macOS where existing mobile devices created before the Metal engine switch reported that they were made on another operating system, and relaxed the SQLite mobile driver constraint for Metal (`avo`) and MuMuPlayer 12 (`mumu12`).
- Reduced background GPU and viewer frame rate for inactive mobile device windows, and updated the hardware GNSS simulator live when changing Virtual GPS coordinates.

## 0.2.10 (2026-11-21)

- Switched AnyMobile on macOS to the Metal-accelerated Hypervisor.framework engine (`avo-vmm`), pre-installed Aurora Store in the base image, and redesigned the Mobile device deck.

## 0.2.9 (2026-11-21)

- Mobile offers a card grid and a Web-style list, and remembers the selected view.
- Settings → Mobile engines shows installed and available versions and lets Pro users check for and install updates manually.
- Official AnyMobile Metal can replace a development runtime without downloading an existing Android image again.
- The sidebar remembers whether Platforms and Tags are collapsed.

## 0.2.8 (2026-11-20)

- AnyBrowser automatically downloads compatible updates; profiles use the new engine the next time they open.
- On Apple Silicon Macs with Pro, AnyMobile updates when all devices are stopped. Existing QEMU devices keep their data and driver; Metal can be installed alongside them for new devices.
- Turn off automatic checks in Settings → Version to keep engine updates manual.

## 0.2.4 (2026-11-12)

- Mobile: synchronized UX with Web profiles using a 2-column split layout and rightbar drawer (`MobileDrawer`), with batch selection checkboxes, bulk action bar, numbered serial `#`, drag-and-drop reordering, and container query responsive layout.
- Proxies: synchronized UX with Web profiles using a split-layout rightbar drawer (`ProxyDrawer`) with Overview, Network & Location, and Used By tabs, and added support for `https://` and `socks5://` schemes when importing proxy lists.
- Launcher: closing browser sessions now exits silently in the background without stealing focus or activating AnyProfile when AnyProfile is minimized, hidden, or running in the menu bar.

## 0.2.3 (2026-11-11)

- Proxies: added an **Add proxy** button and modal dialog to add individual proxies directly, and added full support for **HTTPS** upstream proxies (relay, GeoIP check, SQLite schema, Keychain).
- macOS: closing the window (`X` or `Cmd+W`) now hides AnyProfile to the menu bar instead of quitting, with a menu bar tray icon showing live session status and quick actions (Open, Settings, Check for Updates, Stop All Sessions, Quit).

## 0.2.2 (2026-11-09)

- Mobile: added real-time creation progress bar, 1-click Aurora Store installation in UI, auto-install Aurora Store on first boot with app permissions, and `device_install_aurora` MCP tool.
- Proxies: auto-normalizes Oxylabs endpoints, surfaces auth rejection and upstream 401/407 on import and checks, and adds Oxylabs recommended badge.
- Catalog & Recipes: added Meta Business Suite platform and recipe for Facebook and Instagram Reels.
- Agent automation: handles clickable container ancestors in element coverage, ignores `iron-overlay` backdrop coverage, and automatically releases lease on profile stop.
- Build & Signing: prefers Developer ID certificate for local build signing.

## 0.2.1 (2026-11-07)

- Creator Tools opens in a modal dialog, includes the Craft App Suite, and hides the Pro invitation when Pro is active.
- Settings adds a concurrent launch ceiling, live language switching, and live storage path refresh.
- MCP adds Antigravity client setup and improves lease and recording automation.
- Mobile supports split APK bundles (`.apks`, `.xapk`, `.apkm`), 1-click Aurora Store installation, and keeps recording active without idle pause.
- Backups re-encrypt cookies across machines and carry the Pro license state cleanly.
- Removed Scheduled Posts; the old queue data remains in the database.
- Updated the proxy recommendations and added Oxylabs and DataImpulse.

Engine 0.5.1.157 (261107):

- A window no longer paints at the pixel ratio its persona claims. The profile's
  device pixel ratio was written into the screen info the renderer lays out and
  rasterises with — a rendering scale, not a fact a page reads. A seed that drew a
  1x panel (an external 1080p or QHD display on a Mac mini) therefore painted the
  whole browser at half the density of a 2x display and let macOS upscale it, so
  every page arrived soft with faint text, the same look the colour-gamut fix
  removed from a different surface. The ratio is now the display's own, while
  screen.width and height, colour depth, gamut and HDR still come from the
  profile: what a page reads about its display is unchanged. Existing profiles
  move to this build on their next open, because the catalogue digest is the same.

Agent profile management (261104):

- An agent can now manage profiles, not only drive them: 10 new MCP tools
  (`app_status`, `proxy_list`, `profile_create`, `profile_update`,
  `profile_trash`, `profile_restore`, `profile_purge`, `proxy_assign`,
  `proxy_check`, `extension_set`) create profiles, file them in folders and
  tags, assign proxies, turn extensions on and read the app's state. They are
  off by default and appear only when Settings → Local API → "Let agents create
  and change profiles" is on, so an agent cannot call what you did not allow.
- The destructive ones say so twice: `profile_trash` needs `confirm: true`, and
  `profile_purge` needs the profile's exact name; a proxy change is refused
  while the profile is open, because its browser keeps the network it started
  with. Tool answers carry the profile's fields, never its identity seed, its
  saved accounts or a proxy username.
- Errors can now carry a disposition: `retry: "safe"` (call again after the
  step named in the message, like taking a new snapshot) or `retry: "never"`,
  both in the REST error body and at the end of an MCP tool error. Scripts and
  agents stop guessing whether a repeat can help.

## 0.2.0 (2026-11-04)

Pro membership (261104):

- Pro no longer repaints the app. Membership used to swap the working accent to
  the Tailwind violet ramp and wash the sidebar with a radial gradient, so a
  paid user's primary button changed colour — and the only thing a colour then
  said was "you are on the paid tier", while the same hue everywhere else still
  meant "this is the action". Pro is now a material: a seal on the account row,
  a firmer rule on the rail, a deeper surface under the Pro blocks. The accent
  stays blue for everyone.
- One membership marker instead of two. The "PRO" chip in the brand row (9px,
  letter-spaced, uppercase) is gone; the account row at the bottom of the rail
  carries the seal, the name and the state, and it is the only place that does.

Profile status (261104):

- A profile whose last open failed now says so in its row ("Did not open",
  hover for the launcher's message) and counts under "need attention". The
  message used to exist only until the page error cleared, so a browser that
  died before its window appeared left the row looking merely closed, and the
  retry looked like the first attempt.
- A profile with no proxy reads "Real IP" instead of a green "OK": the direct
  connection is not a healthy state of a profile built to travel through a
  proxy, it is the one thing such a profile should not silently be.
- A narrow window still shows which proxy a profile uses. The proxy column is
  the first thing dropped when space runs out, which took away the one fact
  that decides whether a profile is safe to open; the row now carries the
  proxy beside its name instead.

Engine colour (261104):

- AnyBrowser no longer paints wide-gamut pages for a display the machine does
  not have. The profile's colour-gamut and HDR claim used to be written into the
  display colour spaces, which also told the compositor to paint every
  wide-gamut layer into that claimed display: Meta Business Suite, written in
  `color(display-p3 …)`, arrived washed out, with a cyan "Create Post" where
  Chrome paints #3576b9, faint text and no card borders. The two media features
  are now answered from the profile in Blink (0165) and the display spaces stay
  the real ones (0166), so what a page reads is unchanged while what the
  compositor paints is the page as written. The engine was rebuilt
  (0.5.1.156, Chromium 156.0.8078.74) and the pin's hashes updated.

Code signing (261104):

- The app and the engine are signed with the same Developer ID (Cassau, LLC,
  team 25C8SNXS6Q), the hardened runtime and a secure timestamp, and the engine
  archive is published on its own pre-release with its URL, hashes and team
  pinned in the build: a profile will not start on an engine whose signature
  does not name that team.
- Every Mach-O in the engine archive is signed on its own, and each helper gets
  its own entitlements — `allow-jit` for the renderer and the GPU process,
  library validation off for the plain helper. Signing them all with the app's
  entitlements produced a bundle that passed every local check and then could
  not start a renderer under the hardened runtime: the page died with "V8
  process OOM (Failed to reserve virtual memory for CodeRange)" and the profile
  reported "browser failed".
- The archive no longer carries AppleDouble `._` entries. `ditto` stores
  extended attributes as those entries, and `unzip` writes them out as real
  files, so a bundle sealed a moment earlier read as modified for anyone who
  unpacked the zip by hand; the packager now keeps them out and stops if one
  reappears.

Cookie safety (261103):

- A profile's cookie jar is copied aside before every launch (a few tens of kB,
  ten copies kept). When a launch finds that the jar lost most of its cookies —
  what happens when the folder is opened by a build or a tool whose key differs,
  because a browser deletes every cookie it cannot decrypt — the last copy is
  put back before the browser reads it, so the accounts are still signed in
  instead of showing a login page. The emptied file is kept beside the copies
  and the event is written to the log.

Window focus (261103):

- A profile opened from the app now raises its own window once the browser has
  actually created it. It used to ask too early: the app became active while
  the window did not exist yet, and the window that appeared a moment later
  stayed behind, so it looked open but nothing on it answered until "Bring
  window to front" was clicked. The raise is verified and retried a few times,
  and never fought for once the user has moved to another app.

Engine settings (261103):

- The engine list says it at the top now: a profile keeps the engine it was
  created with, and the default engine applies to new profiles only. After
  switching, a toast names the profiles that stay on their own engine, so the
  next Open is not a surprise.

Proxy table (261102):

- The proxy list has fixed columns now: a long label, host, timezone or note is
  cut with an ellipsis (with the whole value in its tooltip) instead of spilling
  over the column beside it, and the table no longer grows past the window.
- "Used by" names one profile and counts the rest ("+4"), every name in the
  tooltip, instead of wrapping five chips into the rows below.
- On a narrow window the expiry column steps out and its room goes to the
  status chip and the names; the date stays whole at every width.

Colour and contrast (261102):

- Hover, selection and state tints were nearly invisible on the white table
  (1.04-1.12:1); they are now steps you can see and tell apart: hover 1.18:1,
  selected 1.23:1, selected under the pointer 1.34:1, in both themes.
- Hovering a selected, running or agent row now darkens it. Those states used
  to override the hover rule, so the row gave no feedback at all.
- The row whose drawer is open, and the row being dragged, carry a 3px accent
  bar at the left edge, so "selected" and "the one I am looking at" are no
  longer the same picture.
- Text selection (drag over a field or a name) is a real blue tint with 12:1
  text instead of a near-white wash; the keyboard focus ring is stronger; the
  faint text used for machine names and placeholders went from 2.6:1 to 4.0:1.
  The Pro theme gets its own violet selection tint.

Row menu (261102):

- The "⋯" menu on a profile row no longer hides behind the action buttons of
  the rows below, and no longer gets cut off at the bottom of the table: it is
  rendered in a layer of its own, follows its button when the table scrolls,
  and flips above the button when there is no room below it.

Window focus (261101):

- Mobile devices opened in a row now stand side by side instead of every first
  window landing on the same spot at the right edge: a phone is tall and
  narrow, so four fit across a 13-inch screen, and the fifth steps slightly off
  the first column. Each device still remembers where the user left it.
- Opening one profile brings that browser to the front. It used to open behind
  the app and then be pushed back several times while starting, which looked
  like the window flickering.
- Opening several profiles at once lays them out in a grid behind the app and
  then raises the whole set once, the first window keeping the focus, so they
  neither land on the same spot nor take the focus from each other. A toast
  says how many opened. The API and agents still open browsers without
  touching the focus.
- Past six windows the grid is skipped, since every pane would be too small to
  work in; the toast offers to arrange them by hand instead of pretending it
  did. ⌘1…⌘9 brings the nth open browser to the front, numbered in the same
  order the windows are arranged in.
- Arrange windows now leaves the window in the first cell in front, instead of
  whichever window happened to be activated last.
- A profile's first window opens at a size the web is laid out for (1280 wide,
  at most 900 tall, fitted to the work area with a margin, stepped for each
  window already open). Chromium keeps whatever size and position the user
  leaves it at afterwards.

Fingerprint reference (261101):

- A profile measured on an older Chromium build no longer reports
  "Fingerprint changed" on every launch. The reference is renewed when the
  browser itself moves to a new Chromium build, and a drift that only the
  build decides (user agent, canvas, WebGL) reads as a warning instead of a
  red alert. Profiles left with a reference from the Apostate build get a
  fresh one on their next launch.

Agent automation (261101):

- MCP agents can find an element by text, role and name, label or test id
  (`find`, `click_text`, `device_find`, `device_tap_text`) and pass a `target`
  object to `click`, `type`, `device_tap` and `device_type`. A step no longer
  needs a full snapshot first; `find` returns refs only, and ambiguity returns
  the candidates instead of guessing. Targets wait up to five seconds for the
  element to appear, so a script does not need a sleep. Mobile adds
  `device_long_press`, `device_drag`, `device_pull_file`, clipboard read/write
  (typed unsupported where Android blocks adb), notifications, and
  camera/microphone/location/notifications/photos permission grant/revoke.
- Web agents can hover, double-click, right-click and drag; `snapshot
  mode=interactive` drops static text; `captcha_check` detects a challenge and
  tells the agent to hand it to the user instead of looping.
- MCP now keeps a per-session lease on `open_profile`/`open_device` (stateful
  streamable sessions), so two agents cannot drive one profile at once — every
  tool on the profile, not only `open_profile`, checks the lease.
- `anyprofile record` records intent steps into a flow JSON (`secret: true`
  keeps typed text out); replay with `anyprofile run`. Automation examples and
  a pass/fail/wall-time harness live in `examples/automation/` and
  `scripts/automation-eval.sh`. Target clicks
  wait for a stable, enabled element, and every MCP call leaves a JSONL trace
  under `logs/traces/` (tool, profile/device, ms, ok, error — no page content).
- Scripts can drive the same actions over HTTP: `/v1/act`, `/v1/run`,
  `/v1/find`, `/v1/trace`, with a TypeScript client, a Python client and a
  dependency-free `anyprofile run flow.json` CLI. HTTP sessions lease a
  profile/device for 60 s with a heartbeat, so two scripts cannot silently
  share a tab.

Pro licence v2 (261031):

- Pro now uses a signed Ed25519 JWS certificate bound to a per-computer
  device key, not just a bearer key. The app verifies it offline, with
  per-kind grace: subscription 7 days, gift 30 days, lifetime five years.
  Lifetime means permanent use plus 12 months of updates/support.
- The owner can grant a lifetime/test licence or create a promo/paid gift
  code without Stripe (`pro/tools/admin.sh`). Gift codes are one-time,
  hashed at rest, and extend the licence already on the computer. The app's
  Pro page has a gift-code field; the UI still calls the feature Mobile.
- A customer can buy a one-year gift from Settings → Pro → Buy a gift. This
  uses Stripe `mode=payment` and the `pro_gift` lookup key; create that
  one-time price before enabling the button in production.
- Customers can manage Pro devices without a password: `/manage` sends a
  20-minute email link to `/manage/devices` to remove one device or reset all.
- Stripe subscriptions keep working and can activate the new certificate.
  The old key path remains for one release.

AnyMobile (261031):

- Mobile now has automation presets (Automation 2 GB/2 CPU/540×960,
  Balanced, Interactive), headless starts for agents, a persistent ADB shell,
  soft/hard reset with a clean-disk snapshot, per-device metrics and the
  `device_reset`/`device_metrics`/`device_show` MCP tools. The app UI still
  calls the feature Mobile and opens a window when the user presses Open.
- Mobile devices now go quiet when nobody uses them: a device without a window
  turns its screen off after 15 s and, after two minutes without a tool call,
  has its vCPUs frozen — CPU near 0, RAM and apps intact, about 60 ms to thaw.
  Screenshots and input wake the screen automatically. scrcpy is capped at
  30 fps / 4 Mbps so an idle window does not heat the Mac.
- Mobile devices can be watched inside the app: **View in app** opens a JPEG
  preview (about 2-3 frames a second) with tap, Back and Home. It is a quick
  look, not a replacement for the smooth scrcpy window.
- The scrcpy window now remembers its position per device, can stay always on
  top, and the row menu can take a screenshot (`~/Pictures/AnyProfile`) or
  record up to three minutes (`~/Movies/AnyProfile`).
- Mobile devices start fast again: closing one saves its RAM state (about
  2.5 GB per device) and reopening it takes 2.6-4.4 s instead of a ~28 s cold
  boot. The Mobile page has a **Fast start** switch that also deletes the
  saved states when turned off. A saved state is valid only for the same
  runtime, image, shape and disks; a restore, reset or crash makes the next
  open cold.

- The Mac mobile runtime is now **AnyMobile**, its internal name: the Pro
  folder is `anymobile/`, its engines are `anymobile` and `anymobile-image`,
  and packages, records and scripts use those names. The app keeps calling the
  feature **Mobile** everywhere. `android-vm` 1.0.0 was never published; the
  old engine id is only kept in historical notes. The runtime now ships its
  GPL/Apache/BSD texts and an `anymobile/verify.sh` gate before publishing.
- Legacy Apostate databases migrate again: the pre-option 0.5.1 profiles that
  migration 21 was written for are verified and rewritten to AnyBrowser after
  a backup, templates follow, the saved default engine is fixed by schema 23,
  and schema 24 moves those profiles to the AnyBrowser release that replaced
  Apostate 0.5.1 (`0.5.1.156`). Unknown or post-option Apostate rows still
  fail closed. Launch history no longer blocks the migration.

Canvas noise on for new profiles (261102):

- Profiles created from now on opt into the profile-seeded readback noise, so
  two profiles on one machine no longer share a canvas hash. It is the same
  switch as before; what changed is the rule behind it: a pixel moves only
  where the window around it holds an edge, and a canvas that only filled
  pixel-aligned rectangles is left exact. Measured with the packaged build:
  Pixelscan "consistent, no masking" with the noise on, IPhey 100, one hash
  across all seven readback routes, two seeds rendering different canvases.
- Profiles created before today keep their stored value, so their pixels do not
  move; their canvas hash stays what it was.

Geolocation from the profile (261102):

- A profile that has a position — copied from the proxy exit — now answers
  geolocation with that position instead of blocking it, and the permission is
  allowed so a page that asks gets an answer. A profile without a position is
  still denied, so no site ever gets this computer's real location. The engine
  answers once a second, so `watchPosition` keeps working.
- The engine needed three pieces, not one: the provider, a system-layer source
  that answers kAllowed (macOS never granted this binary Location Services, so
  the page stayed at `prompt` with a provider installed), and installing that
  manager where the platform one is, because the permission layer and the
  device service both read the process singleton.
- Measured on the rebuilt engine: no flag → `prompt`, deny preference →
  `denied`, flag with the preference allowed → `granted` and 52.5200/13.4050.

Canvas readback policy (261102):

- The engine is rebuilt from `156.0.8078.74` with the same 119 patches plus one
  more (0163). Two surfaces every machine renders identically no longer move
  when the opt-in readback noise is on: a canvas holding only pixel-aligned
  solid rectangles, and a smooth WebGL ramp. Measured with the new
  `tools/bench/canvas-routes.mjs`, which decodes every route in Node: 15.13 % of
  the solid-rect canvas and 91.11 % of the WebGL ramp moved before, both are 0 %
  now, two seeds still render different text canvases, and all seven readback
  routes still return one answer for one canvas.
- New `tools/bench/context-gate.mjs` asks one browser the same questions in
  eight execution contexts (main frame, Worker, SharedWorker, ServiceWorker and
  four iframe kinds) and passes on this build, with a spoofed identity and
  across two launches of one profile. It also passes real Chrome on this host,
  so the checks are calibrated on a browser that is not ours.
- The noise switch is still off for new profiles: the detector run that would
  decide it (pixelscan, fv.pro) needs a proxy.
- Rebuilt on Xcode 27.2. The pinned macOS SDK 26.5 is gone, so this build used
  Command Line Tools 26.2, and `scripts/configure.sh` now names the missing SDK
  instead of dying silently; Xcode 27 also splits out the Metal toolchain, which
  the build downloads once (`xcodebuild -downloadComponent MetalToolchain`).

Security rebase (261031):

- The macOS engine is now Chromium 156.0.8078.74 (the 28–29 October stable
  update: 52 fixes, four critical) instead of .48. All 119 patches applied
  cleanly and the persona catalogue now declares build .74. This is a local
  ad-hoc build: the built-in download URL is still a placeholder and no
  Developer ID/notarization is attached, so installing from the catalog still
  fails closed.
- Two profiles are now compared by Visitor ID and the rest of the composite
  identity; a shared canvas hash on one machine is no longer treated as a
  failure, as real Chrome on the same Mac behaves the same. The manual test
  guide was updated; canvas readback noise stays off.

AnyBrowser identity (261030):

- New profiles now draw a seed the installed AnyBrowser can serve in full. On a
  machine with fewer cores than the chip a seed claims, the engine refuses to
  raise the core count, which used to produce a machine that cannot exist (an
  Apple M4 with eight cores). Profile creation asks the engine for the
  composition, keeps drawing until the chip fits this machine, and pins the
  cores and memory it composed. It costs about 0.1 s per profile. Profiles
  created before this change keep their identity.
- A profile moved to a machine with fewer cores than it was composed with is
  still clamped so it stays usable, but the launch now records a warning naming
  the pinned and the available values instead of changing it silently.
- If AnyBrowser is installed but cannot report what a seed composes, profile
  creation now fails with an error instead of silently pinning this computer's
  machine. Creating a profile before the engine is installed is refused with an
  "install it first" message, and the welcome screen keeps Create disabled until
  the engine is installed.

Proxy affiliate links (261027):

- "Buy proxies" now opens our affiliate referral links for IPRoyal, NodeMaven,
  Decodo, Proxy-Seller, MarsProxies, Evomi, ProxyEmpire, Infatica, 9Proxy,
  Coronium and LTESocks. SOAX, Massive and Froxy still open their home pages
  until their referral links arrive. The dialog already discloses that some
  links are referral links and that the price you pay does not change.

Corrective review (261027):

- Restore folders and user templates with encrypted backups, remapping same-name
  folders before restoring profiles; failed imports still roll back atomically.
- Launch queue is FIFO, cancellable and deduplicated; adopted browsers count
  toward the ceiling, and StopAll cancels pending starts before freeing slots.
  Queued profiles now show a cancel action in the table and drawer.
- Folder bulk moves are atomic; partial folder ordering and concurrent name
  uniqueness are enforced. Template defaults are validated and applied before
  the profile-created notification.
- Profile paging has a stable tie-breaker and order index; backend search folds
  Vietnamese accents. An in-repo benchmark harness measures a 50-row
  page at ~0.44 ms on the development M2 (not an end-to-end UI measurement).

Upgrade round 261027 (backend and API first; the matching screens land
separately, so some of this is not visible in the app yet):

- Launch ceiling: the app can cap how many browsers start or run at once
  (setting `max_concurrent_launches`, 0 = unlimited); extra starts queue
  instead of overwhelming the machine. Set it from Settings once the
  settings section ships; the API binding is `SetMaxConcurrentLaunches`.
- Faster profile lists: listing now loads accounts and extensions only
  for the profiles it returns, and the list API can page
  (`ListProfilesPage`). On the benchmark machine a 50-row page costs the
  same ~1.4 ms and ~0.22 MB whether the database holds 100 or 500
  profiles; a full 500-profile list still costs ~2.1 MB per call.
- Folders (backend and API): file each profile in at most one folder,
  filter the list by folder or by unfiled, move profiles in bulk, and
  delete a folder without ever losing a profile — its profiles move to
  another folder or to unfiled, and a profile restored from the Trash
  keeps its folder.
- Profile templates (backend and API): built-in presets for TikTok,
  YouTube, Facebook and a blank one, plus user templates that can be
  created, edited, duplicated and deleted. A template carries a site,
  start page, language, notes, tags, engine and folder, plus a proxy
  recommendation note — never a proxy, a secret or a cookie.
- Engine renamed: the default engine is now AnyBrowser, the project's own
  Chromium fork build (pro/chrome), replacing the upstream Apostate
  download. Existing profiles and templates are rebound automatically
  (migration 0021); seeds and personas do not change, so profiles keep
  their machines. The placeholder Google API key variables are no longer
  exported at launch — AnyBrowser builds are keyless. The first
  AnyBrowser build is not hosted yet, so engine installs stay unavailable
  until it is published.

## 0.1.0 (2026-10-24)

The first public release. Earlier builds numbered 0.1.0 and 0.1.1 were never
published; what they had is listed under them below and is all in this one.


- AnyProfile Pro: buy it by the month or the year in Settings (card, Apple
  Pay, Google Pay); the key activates by itself. Pro brings tested recipes and
  scripts (who is still signed in, posting to YouTube Studio and TikTok) and
  keeps them up to date, for AI agents or one command.
- Proxy status tells the truth: a proxy whose check fails shows "Not
  answering" instead of "Working", Check all says how many did not answer, and
  only proxies that answered are handed out as the next free one, so a dead
  proxy no longer blocks first-run setup.
- Mobile devices (beta): the Mac's Android runtime comes with Pro, from the
  license server, signed with the Pro key, its source a click away on the
  Mobile page (QEMU is GPL-2.0). Until it is out, the Mobile page says
  "Coming soon"; it arrives with no app update. While a device runs, its proxy is tried every two minutes and
  the Mobile page says when the device has no network.
- Smaller fixes: dates follow the app's language, proxy paste errors are
  translated, an error leaves with the screen it was about, a closed profile
  no longer warns that its DevTools port is open, trashing a mobile device
  offers Undo, and downloads say when they are checking and unpacking.
- Mobile devices, part of AnyProfile Pro: separate Android devices, each with
  its own apps, data and proxy. On a Mac they run as LineageOS (Android 16)
  virtual machines that the Mobile page downloads; on Windows, as LDPlayer 9
  instances. A device reaches the internet only through its proxy, DNS
  included; UDP, ping and IPv6 are blocked, and a dead proxy means no network,
  not your own IP. Timezone and language follow the proxy's country. Devices
  can be backed up, restored and trashed like profiles. Apps can still tell a
  device is a virtual machine or an emulator (docs/mobile.md).
- AI agents drive mobile devices over MCP: list, open and close them, read
  the screen, tap, swipe, type in any language, take screenshots, open apps
  and links, and push files or APKs from the uploads folder (docs/mcp.md).
- macOS downloads as a disk image: open it and drag AnyProfile onto
  Applications. The in-app updater keeps using the .zip. The release
  workflow can sign with a Developer ID and notarize the image, which lets
  macOS open it without "Apple could not verify"; it does so once the Apple
  secrets exist (docs/releasing.md).
- Installers are English only, the disk image included. The Windows
  installer names Cassau, LLC as publisher, offers to run AnyProfile when it
  finishes, and asks to close a running AnyProfile instead of failing to
  replace it.
- Easier to read and to start with: wherever a profile would use your real IP
  (first-run setup, New profile, the profile panel), Buy proxies is one click
  away. Settings has a list of sections, starts with everyday options and
  folds away the older Fury engine until a profile needs it. A row's Open
  button turns blue only on the row you point at, Close no longer looks like
  deleting, and "Real IP" shows in amber. Plainer words for sticky proxies
  and for a profile's device before its first open.
- Setup says how big the browser download is before it starts. "Add
  extensions in Settings" is a link to that section. The Platform column
  keeps its header in a narrow window, and the profile list loses its refresh
  button: it updates by itself.

### From the unpublished 0.1.1 (2026-10-18)

- Engine versions: Settings → Engines lists every version of Apostate and
  Fury, to download or remove. New versions arrive in the signed latest.json,
  without an app update; profiles move to a newer version on their own when it
  keeps their machine.
- Fury 0.4.5: its macOS core is rebuilt (0.3.8) so a profile closes when its
  window does, from the second launch on too. Same Chrome 155.0.8059.39; the
  machines of macOS profiles are unchanged.
- Buy proxies: 14 providers suited to long-lived accounts, with their logos and
  proxy types, filtered by type; the button is green so it stands apart.
  Opened in your browser.
- Settings → Support AnyProfile: donate through GitHub Sponsors or by card
  (Stripe).
- Creator tools: PostClaw, plus free open-source apps to edit video, record the
  screen, caption, clean up audio and upscale images.
- AI agents: Claude Code and other MCP clients open profiles and work in
  their browsers (read, click, type, screenshots, network requests) through
  the local API, without opening a DevTools port. See docs/mcp.md.
- Agents can upload files, only from AnyProfile's uploads folder, including
  through upload buttons that open a hidden file input (YouTube Studio).
- Recipes: step-by-step instructions for agents, dropped into the recipes
  folder, offered as MCP prompts. Starter scripts for Playwright, Puppeteer
  and Python in examples/.
- Profiles opened by the local API or an agent open behind the app you are
  in, and the agent works there without bringing the browser to the front;
  Focus on the profile's row shows it.
- The row of a profile an AI agent is driving pulses violet, like a
  recording light, instead of an Agent chip in the Status column.
- An agent's open_tab opens a tab in the profile's window instead of a
  window of its own, which looked like a second browser.
- Google sign-ins last across restarts. The browser joined each Google
  sign-in made on the web (Chrome sign-in, Dice), failed to get a token of
  its own, and on the next launch signed the web out to match. "Allow Chrome
  sign-in" is now off in every profile, so the browser leaves Google's
  cookies alone.
- Keychain asks at most once per new version, when the app starts. Every
  secret now lives in one encrypted file (secrets.vault) whose key is the
  only Keychain item. Secrets saved before move in at launch, and their old
  Keychain items are removed, as is a secret's item when it is deleted. Before,
  each secret was its own item and macOS asked again for each one after an
  update, often when a profile was closed.
- Closing a profile's last window brings you back to AnyProfile instead of
  pulling you to another desktop: AnyProfile takes the focus, then the
  browser quits behind it (a front app that quits lets macOS pick any app,
  maybe a full-screen one elsewhere). Apostate only: Fury quits by itself
  with its last window.
- Quitting AnyProfile leaves you on the desktop you are on: it hands the
  focus to the app whose window is on top there before it goes.
- Open no longer brings the new browser to the front: it opens behind the
  app, so several profiles can be opened in a row, and the screen stays on
  the desktop you are on. Focus on the row shows it.
- Close snapshots are about 20 times smaller (a few MB instead of ~30 MB)
  and quicker: they leave out the sites' Cache API storage and the
  components Chromium downloads again by itself. Restoring one keeps the
  components already on disk.
- A closed profile drops Chromium's copies of its downloads
  (component_crx_cache), about 60 MB a profile.
- An engine version no profile uses is removed at launch once a newer one is
  installed (~330 MB each). The newest installed version always stays.
- One proxy for several profiles is a normal choice: the new-profile dialog
  no longer warns about it. The proxy picker still names the profiles that
  use each proxy, and Auto still picks a free one.
- New profile: with Auto as the default and no proxy free (or, for several
  profiles, not enough free), the dialog starts on No proxy instead of
  blocking Create until a proxy is chosen. The real-IP note says so.
- Backup and moving to another computer (Settings, and the first-run page):
  one file with every profile and its logins, the proxies, accounts,
  passwords, keys, extensions and recipes, encrypted with a password you
  choose. Restoring adds only what the computer does not have; nothing there
  is changed. Until now the keys stayed in this Mac's Keychain, so a new or
  broken computer meant every profile signed out.
- Updates: a newer version is downloaded and verified in the background, so
  updating is only a restart ("Restart to update"). An app left open for
  days still learns of a release (looked at every 6 hours, asked at most once
  a day). After an update, "What's new" shows its notes once. On macOS the
  AnyProfile menu has Check for Updates… and Settings… (⌘,).
- Arrange windows: with two profiles or more open, the status bar (and ⌘K)
  puts their windows side by side on the screen AnyProfile is on. Windows on
  another desktop are moved but not brought up, so the screen never jumps.
  Scripts and agents cannot resize windows.
- Agents get through browser dialogs: alert and confirm are answered OK,
  prompt is cancelled, and "Leave site?" keeps the page the first time (asked
  again, it leaves); each is reported in the tool result. Before, a dialog
  froze the tab and every tool after it.
- Agents reach iframes: snapshot shows their content with refs (e12f1),
  same-site and cross-site ones (sign-in boxes, captchas), and click and type
  work there. New tool select_option for native drop-downs.
- Closing a profile on macOS asks the browser over its DevTools pipe first,
  then with SIGHUP: a few browsers whose last window had just closed did not
  hear the signal and were killed, losing their newest cookies.
- Drag profiles into your own order, by the row or the grip beside its
  number (or focus the grip and press ↑ ↓): the row follows the pointer, the
  others slide aside, and it glides into place. The order is kept, pinned
  profiles stay on top, and new ones come last. Works when the list is
  sorted by #; dragging in another order says so, with a button to sort
  by #.
- Arrange windows lays them out in the list's order, not in the order the
  browsers happened to start. Opening several profiles at once arranges
  their windows side by side, behind AnyProfile, while 9 or fewer are open
  (more would be too small to use; Arrange still does it).
- The profile table no longer grows when a profile opens or its status
  changes: the row's buttons keep one width, a long status is cut (hover
  shows it whole), and the buttons stay at the right edge. Columns fold
  away by the room there is, measured with a profile running, so the table
  fits from the smallest window with the details open to a wide screen.
- Settings copies the MCP setup for the agent you pick: Claude Code, Codex
  CLI, Gemini CLI, OpenCode, Cursor, VS Code, Windsurf, or the plain JSON,
  and says where to paste it. The Claude Code command now adds AnyProfile for
  every folder (--scope user), not only the one it ran in. docs/mcp.md walks
  through each agent and what to do when one does not connect.
- Moving profiles to the trash works the same from the row menu, the
  selection bar and the details drawer: at once, with an Undo in the notice
  (the drawer asked first; the others said nothing).

### From the unpublished 0.1.0 (2026-10-17)

First beta.

- Profiles with their own cookies, proxy, timezone, languages and fingerprint,
  on Apostate (default) or Fury.
- macOS on Apple Silicon and Windows 10/11 x64. Windows profiles carry a
  Windows fingerprint; a profile opens only on the OS that created it.
- Several platforms per profile, with start pages that follow the proxy's
  country (TikTok Shop, Shopee, Lazada, Amazon seller centers).
- Proxy checks with warnings for a changed country or timezone and for an IPv6
  exit elsewhere.
- Accounts with passwords and 2FA codes, extensions per profile, bookmark
  import, snapshots, a local API for scripts.
- In-app updates with signed releases, and Copy diagnostics for bug reports.
