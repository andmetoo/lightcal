# Changelog

All notable changes to Lightcal starting with `1.4.0` are documented in this file. Earlier releases through `v1.3.4` are listed on [GitHub Releases](https://github.com/andmetoo/lightcal/releases).

## [1.5.1] - 2026-12-24

### Added

- **12-hour time (`#99`):** **Settings › Calendar › Time format** switches between `14:30` and `2:30 PM`.
  - It applies to event times, the last-refresh time, the time in the tray icon and the local event editor.
  - AM and PM follow each language, such as `p. m.` in Spanish and `午後` in Japanese.
  - 24-hour time stays the default.

### Changed

- Rows in **Settings › Calendar** are 2 px shorter, so the tab still fits without scrolling.

## [1.5.0] - 2026-12-22

### Added

- **Several Google and Outlook accounts at once (`#54`, `#97`, [ADR 0018](docs/decisions/0018-multiple-accounts.md)):**
  - Connect up to five Google and five Outlook accounts. Each has its own card in **Settings › Accounts** with its calendars, **Show all** / **Hide all**, **Sign in again** and **Disconnect**.
  - With three or more connected cards, calendar lists start collapsed; warnings stay visible.
  - Event details show the account address when two or more accounts share a provider.
  - Existing accounts and selected calendars carry over. The previous credentials file or Keychain item is left in place.
  - If saved connections cannot be read, Settings explains why and offers **Try now** or **Start over**.

### Changed

- One **Refresh** button above the account cards replaces the per-card buttons.
- Updated dependencies, including `tray-icon` 0.28, `ureq` 3.6 and `windows-sys` 0.101.

## [1.4.0] - 2026-12-09

### Added

- **Seasonal winter Snow decoration (Dec 1 – Mar 1, [ADR 0020](docs/decisions/0020-winter-garland.md)):**
  - Replaced the **Koi pond** switch in **Settings › Calendar** with a mutually exclusive **Decoration** segmented selector (`Off` / `Koi`, plus `Snow` from December 1 through March 1 inclusive by local system date), localized across all 10 languages.
  - Added a top-bezel three-arc retro teardrop garland (`WinterGarland`) with passive hover brightening that never blocks header controls, plus scale-aware inter-row seven-arch teardrop strands (`WinterRowGarlands`) across `Standard`, `Large`, and `Larger` sizes and optional week numbers.
  - Added single-layer ambient falling snow (`WinterSnowfall`) drawn cleanly over shaded weekday columns, layered bottom snowdrifts (`WinterSnowdrifts`), and agenda-divider snow puffs (`WinterLedgeSnow`).
  - Added a 3-channel International Morse chasing twinkle (`"koona app merry christmas support me"`) driven by the shared zero-idle clock, holding still when hidden, occluded, display-off, session-locked, or when OS Animation effects are off.
  - Saved preferences under `decoration` (`none` | `koi` | `garland`, accepting `"snow"` as a benign alias) with automatic migration from legacy `show_koi: true` and off-season persistence.
- **One-time Thank-You & Quick-Share dialog (`#81`):**
  - Added a standalone centered native `ThanksPrompt` dialog localized in all 10 languages that appears strictly once after real usage (at least 5 calendar opens across 3 distinct days) and persists in `thanks-prompt.json` across upgrades and reinstalls.
  - Included allowlisted actions for GitHub Star, GitHub Issues feedback, Reddit, Telegram and X share intents for `https://koona.app/lightcal`, one-click link copy, and GitHub Sponsors.

### Changed

- **Readability & tactile visual refresh (`#81`):**
  - Bundled `IBM Plex Sans` (OFL) with license packaging across Windows NSIS, portable ZIP, and macOS bundles ([THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).
  - Refined neutral surfaces, WCAG AA+ contrast tokens, hairline borders, and tactile button frames across Calendar, Settings, Local Event Editor, and About; updated README screenshots and banner.
- **Dependencies (`#78`, `#81`):**
  - Updated `muda` to `0.22`, `tray-icon` to `0.27`, and `url` to `2.5.9`.

### Fixed

- Fixed `just publish-release` option parsing (`--allow-windows-only`) in [scripts/release.ts](scripts/release.ts).
- Raised the Bun test timeout for cold `xcrun clang` compiles in macOS script tests (`#81`).
