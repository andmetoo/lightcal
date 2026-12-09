# Documentation

Documentation baseline: October 29, 2026; updated for the public repository on November 1, 2026. The application is implemented; the current version is 1.4.0 (1.0.4 was skipped, so 1.0.3 is followed directly by 1.0.5).

| Document | Purpose |
| --- | --- |
| [Seasonal winter garland](decisions/0020-winter-garland.md) | Mutually exclusive Decoration selector (Off / Koi / Snow), Dec 1 – Mar 1 seasonal visibility, top-edge and inter-row retro twinkle in Morse, snowfall, snowdrifts, and zero idle CPU gating |
| [macOS support](decisions/0019-macos-support.md) | Owner-approved macOS port, EventKit and direct Outlook/Google calendars, menu bar text, and integration gate |
| [macOS builds and releases](macos.md) | Universal bundle, tag workflow, signing, notarization, and remaining acceptance checks |
| [Several accounts per provider](decisions/0018-multiple-accounts.md) | Up to five Google and five Microsoft accounts, account-scoped calendar IDs and credential migration |
| [Local events](decisions/0017-local-events.md) | Events created in Lightcal and stored only on this PC as plain JSON; the "On this PC" calendar |
| [Calendar motion](decisions/0016-calendar-motion.md) | Copy, agenda and month-change transitions; Today underline; Settings unchanged |
| [Calendar hover follow](decisions/0015-calendar-hover-follow.md) | One highlight springs after the pointer across the day grid; stronger selected fill |
| [Ten languages](decisions/0014-ten-languages.md) | German, French, Brazilian Portuguese, Ukrainian, Simplified Chinese and Korean; two-column language menu |
| [Translation review](translation-review.md) | Editorial pass on all interface copy: human wording and Apple writing guidelines, with recommended replacements |
| [Koi pond](decisions/0013-koi-pond.md) | Optional koi swimming behind the calendar grid, off by default |
| [Date size setting](decisions/0012-date-size.md) | Standard, Large and Larger day numbers; the 352 × 444 popup for Larger |
| [Windows-only design refresh](decisions/0011-windows-only-design-refresh.md) | November 1 redesign, new icons, event details, design canvas, macOS dropped |
| [Gray + Teal palette](../design/palettes/README.md) | Owner-selected neutral surfaces, Teal actions, and removal of violet |
| [Calendar status icon](decisions/0010-windows-calendar-tray-icon.md) | Calendar-page tray icon and native raster checks; artwork superseded by ADR 0011 |
| [Windows date numerals](decisions/0009-windows-date-numerals.md) | Historical numeral-only experiment, superseded by ADR 0010 |
| [Google Calendar and platform design](decisions/0008-google-calendar-and-platform-design.md) | Read-only Google scope; its design is superseded by ADR 0011 |
| [Windows installer](windows-installer.md) | NSIS setup, signing, CI, and isolated installer tests |
| [NSIS distribution decision](decisions/0006-nsis-windows-distribution.md) | Owner-approved Windows installer replacing the retired package channel |
| [Release signing decision](decisions/0007-draft-release-signing.md) | Cloud build, local signing for any release status, and explicit publication |
| [Taskbar presence decision](decisions/0005-taskbar-calendar-presence.md) | Persistent taskbar activation and calendar thumbnails |
| [Compact view and account settings decision](decisions/0004-compact-view-and-account-settings.md) | Compact-only calendar and verified account controls |
| [Product](product.md) | Scope, approved choices, and window behavior |
| [Required features](features.md) | Owner-required settings, Windows calendars, event dots, updates, and About |
| [Changelog](../CHANGELOG.md) | Release notes and changes per version since 1.4.0 |
| [Direct providers and updates decision](decisions/0002-direct-calendars-and-updates.md) | Owner-approved Microsoft Graph, private ICS, and signed automatic installation |
| [Provider and update setup](provider-setup.md) | Microsoft registration, root local configuration, ICS, and SimplySign certificate setup |
| [UI framework decision](decisions/0001-ui-framework.md) | Accepted Slint choice, alternatives, evidence, and validation gate |
| [Architecture](architecture.md) | Rust boundaries and platform integration |
| [Roadmap](roadmap.md) | Ordered milestones and acceptance criteria |
| [Validation](validation.md) | Performance targets and functional checks |
| [Implementation audit](implementation-audit-2026-10-30.md) | October 30 review, fixes, observed Windows provider result, and remaining release gates |
| [Open-source readiness](open-source.md) | Contribution, repository settings, licensing, and release gates |
| [Calendar design](../design/README.md) | Design canvas pages, mirrored sources, archived Penpot file |

Decision records, the roadmap, and the validation targets keep their original planning wording. Treat their numbers as proposed targets unless a document marks them as measured. The Cargo workspace (`crates/calendar-core` and `crates/lightcal`), design sources (`design/`), and `just` + `bun` release/signing scripts (`justfile`, `scripts/release.ts`) are implemented.
