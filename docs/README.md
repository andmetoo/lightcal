# Documentation

Current application version is defined in [`Cargo.toml`](../Cargo.toml) and release notes live in [`CHANGELOG.md`](../CHANGELOG.md).

## Current specifications (source of truth)

| Document | Purpose |
| --- | --- |
| [Required features](features.md) | Active product behavior, settings, providers, decorations, updates, and local events |
| [Architecture](architecture.md) | Workspace boundaries, module map, lifecycle, localization, and platform adapters |
| [Product](product.md) | Scope, approved choices, platform split, and window behavior |
| [macOS builds and releases](macos.md) | Universal bundle, tag workflow, signing, notarization, Sparkle, and desktop acceptance |
| [Windows installer](windows-installer.md) | NSIS setup, signing, CI, and isolated installer tests |
| [Provider and update setup](provider-setup.md) | Microsoft/Google OAuth registration, `.env` config, ICS, and SimplySign certificate setup |
| [Validation](validation.md) | Resource targets, functional matrix, and regression check notes |
| [Open-source readiness](open-source.md) | Repository settings, licensing, attribution, and release gates |
| [Changelog](../CHANGELOG.md) | Release notes and changes per version since 1.4.0 |

## Approved / pending backlog

| Document | Status |
| --- | --- |
| [Several accounts per provider](decisions/0018-multiple-accounts.md) | **Approved, not implemented yet.** Current builds still connect one Google and one Microsoft account (`credentials.dpapi` on Windows / macOS Keychain). |
| [Translation review](translation-review.md) | **Partially applied.** Editorial pass on interface copy; several English and localized replacements remain open. |

## Active decision records

| Document | Scope |
| --- | --- |
| [ADR 0020: Seasonal winter garland](decisions/0020-winter-garland.md) | Mutually exclusive Decoration selector (`Off` / `Koi` / seasonal `Snow` Dec 1 – Mar 1), Morse twinkle, snowfall, snowdrifts, zero idle CPU |
| [ADR 0019: macOS support](decisions/0019-macos-support.md) | macOS 14+ support (Intel + Apple Silicon), EventKit + direct Outlook/Google, Keychain, menu bar text, daily update check default |
| [ADR 0017: Local events](decisions/0017-local-events.md) | Single-day events stored on this PC in `local-events.json` (`On this PC` calendar, Windows-only) |
| [ADR 0016: Calendar motion](decisions/0016-calendar-motion.md) | Copy, agenda, and month-change transitions (Settings slide motion and solid coral Today tile updated in v1.3.2/v1.4.0) |
| [ADR 0015: Calendar hover follow](decisions/0015-calendar-hover-follow.md) | Critically damped spring hover highlight across the day grid |
| [ADR 0014: Ten languages](decisions/0014-ten-languages.md) | Ten bundled UI locales and two-column language menu |
| [ADR 0013: Koi pond](decisions/0013-koi-pond.md) | Optional koi background decoration and visibility/occlusion gating (merged into Decoration selector in ADR 0020) |
| [ADR 0012: Date size setting](decisions/0012-date-size.md) | Standard, Large, and Larger day numerals (expanded to `376 × 456` / `376 × 468` in v1.4.0 refresh) |
| [ADR 0011: Design refresh](decisions/0011-windows-only-design-refresh.md) | November 1 redesign, icons, event details; Windows-only restriction superseded by ADR 0019; typography/tokens updated in v1.4.0 (`theme.slint`) |
| [ADR 0010: Calendar status icon](decisions/0010-windows-calendar-tray-icon.md) | Windows tray icon sizing and native raster rules (artwork superseded by ADR 0011) |
| [ADR 0008: Google Calendar and platform design](decisions/0008-google-calendar-and-platform-design.md) | Read-only Google Calendar OAuth scope (visual design superseded by ADR 0011) |
| [ADR 0007: Release signing](decisions/0007-draft-release-signing.md) | Cloud build, local Windows signing, and explicit publication |
| [ADR 0006: NSIS distribution](decisions/0006-nsis-windows-distribution.md) | Per-user NSIS Windows installer replacing MSIX |
| [ADR 0005: Taskbar presence](decisions/0005-taskbar-calendar-presence.md) | Persistent Windows taskbar activation and DWM thumbnails |
| [ADR 0004: Compact view and account settings](decisions/0004-compact-view-and-account-settings.md) | Single compact calendar view and verified account controls |
| [ADR 0002: Direct providers and updates](decisions/0002-direct-calendars-and-updates.md) | Microsoft Graph, private ICS, and signed automatic update installation |
| [ADR 0001: UI framework](decisions/0001-ui-framework.md) | Accepted Rust + Slint without a web container |

## Historical archive (do not use as current spec)

| Document | Notes |
| --- | --- |
| [Original roadmap](archive/roadmap.md) | October 2026 planning milestones; retained for traceability |
| [Implementation audit (2026-10-30)](archive/implementation-audit-2026-10-30.md) | Pre-0.3.0 prototype review and fixes |
| [ADR 0009: Windows date numerals](archive/0009-windows-date-numerals.md) | Superseded by ADR 0010 |
| [ADR 0003: MSIX Store channel](archive/0003-msix-store-channel.md) | Superseded by ADR 0006 |
| [Design canvas notes](../design/README.md) | Early November canvas boards (`352 × 432`, Segoe UI) prior to the v1.3.2/v1.4.0 tactile refresh; current tokens live in `crates/lightcal/ui/theme.slint` |
| [Gray + Teal palette history](../design/palettes/README.md) | October 31 Radix Gray/Teal migration record; superseded by warm matte paper tokens in `crates/lightcal/ui/theme.slint` |

Decision records and archived planning documents retain their original wording for traceability. Treat performance numbers as proposed targets unless explicitly marked as measured.
