# AnyProfile Brand Guidelines

- **Product:** AnyProfile (`v1.2.2`) — Free Open-Source Antidetect Browser (AGPL-3.0) + AnyProfile Pro Native Android 16 Multi-Phone Farm
- **Website:** `https://anytools.world/en/anyprofile` | `https://anytools.world/vi/anyprofile`
- **GitHub:** `https://github.com/D0bby999/anyprofile`
- **Token Authority:** [tokens.css](file:///Users/dobby/Heroin/anyprofile/frontend/src/styles/tokens.css)
- **App Icon:** [appicon.png](file:///Users/dobby/Heroin/anyprofile/build/appicon.png)

---

## 1. Positioning & Core Promise

- **Core Free Tier (Web Antidetect):** 100% Free & Open Source (AGPL-3.0). Unlimited local profiles, Keychain-encrypted cookies, fail-closed loopback proxy relay (`127.0.0.1`), native MCP server for AI agents in zero-focus-steal headless mode.
- **Pro Tier (AnyMobile):** Native Android 16 virtual phone farm on macOS Apple Silicon (Cuttlefish) & Windows (LDPlayer) — 1-click tiling (`⌘⇧A`), live country proxy badges, Master-Window Synchronizer with anti-detect jitter, `<1s` APFS cloning. Regular price: `$8/mo` or `$64/yr`.
- **Black Friday 2026 Offer (Nov 27 – Nov 30, 2026):** **50% OFF Pro Annual** (`$64/yr → $32/yr`, `$2.67/mo`) with promo code **`BF2026`**.

## 2. Brand Voice & Tone

- **Direct, technical, proof-first:** Show real screens, real numbers (`$0`, `$32/yr`, `60fps`, `80–220ms jitter`, `AGPL-3.0`), and real architecture (Keychain encryption, loopback proxy relay, native Cuttlefish VMs).
- **Anti-bloat / Anti-hype:** Never sound like generic SaaS AI copy. Avoid words like "revolutionary", "game-changing", "seamless synergy", "unleash".
- **Bilingual voice:**
  - **EN (Global):** Crisp indie-builder / systems-engineer tone (Hacker News, X, Reddit-native).
  - **VI (Vietnam MMO/Creator):** Thẳng thắn, thực chiến, đánh đúng nỗi đau chi phí Antidetect + Cloud Phone (MMO, TikTok Affiliate, AI Automation).

## 3. Visual Identity & Color Palette

Derived directly from `frontend/src/styles/tokens.css`. **Never use purple/violet AI-slop gradients.**

### Light Mode (Editorial Warm Stone)
| Role | Token | Hex |
|---|---|---|
| Canvas | `--bg` | `#ECEBE7` |
| Surface / Card | `--surface` | `#FFFFFF` |
| Sunken Surface | `--surface-sunken` | `#F8F7F5` |
| Primary Ink | `--ink` | `#1B1A18` |
| Soft Ink | `--ink-soft` | `#45423D` |
| Muted Ink | `--muted` | `#76736D` |
| Hairline Border | `--line` | `#E6E3DD` |
| Strong Border | `--line-strong` | `#D3CFC7` |

### Dark Mode (Composed Obsidian)
| Role | Hex |
|---|---|
| Obsidian Ground | `#0C0F14` |
| Obsidian Surface | `#131820` |
| Dark Hairline | `rgba(255, 255, 255, 0.10)` |
| Light Ink | `#F5F4F0` |
| Muted Light Ink | `#9BA3B0` |

### Accents & Semantics
| Role | Token | Hex | Usage |
|---|---|---|---|
| Primary Accent (Cobalt) | `--accent` | `#3366E6` | Primary CTAs, highlights, badges |
| Cobalt Soft | `--accent-soft` | `#DDE8FF` | Subtle accent pills on light mode |
| Success Green | `--success` | `#12A150` | Free/Verified/Live indicators |
| Danger Red | `--danger` | `#DC3B32` | Competitor price strikethrough, urgency |
| Warning Amber | `--warn` | `#D98324` | Black Friday / Promo code badges |

## 4. Typography

- **UI / Headlines:** `Inter` (500 / 600 / 700 / 800), tight tracking (`-0.025em` to `-0.035em` on display sizes).
- **Code / Metrics / Promo Codes / Shortcuts:** `JetBrains Mono` / `SF Mono` (`tabular-nums`).

## 5. Logo & Asset Rules

- Always use the official `build/appicon.png` on a crisp rounded-square frame (`border-radius: 22%`) with subtle 1px hairline border.
- Never stretch, recolor, or place fake play buttons/timestamps over thumbnails.
