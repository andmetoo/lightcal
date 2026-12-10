# Product plan

Platform update (2026-11-09): [ADR 0019](decisions/0019-macos-support.md) adds macOS 14+ support with EventKit and direct Outlook/Google calendars, Dock and menu bar entry points, and signed automatic updates. Windows-specific requirements below remain Windows-specific. See [macOS validation and release status](macos.md).

## Promise

Lightcal gives Windows and macOS users an immediately available, readable month calendar from the Windows tray/taskbar or macOS menu bar/Dock, with minimal background resource use.

## Approved choices

- Windows (x64) and macOS 14+ (Intel and Apple Silicon); Rust + Slint implementation; no web container.
- One compact calendar, opened from the tray/taskbar on Windows or menu bar/Dock on macOS; a separate settings layout. The owner removed the expanded agenda view on October 30, 2026; see [ADR 0004](decisions/0004-compact-view-and-account-settings.md).
- Taskbar means a normal user-pinned application icon. It does not mean replacing the system clock or embedding a custom toolbar in Explorer.
- GPL-3.0. This repository uses the precise identifier `GPL-3.0-only`.
- Cross-platform scope follows [ADR 0019](decisions/0019-macos-support.md) (which superseded the earlier Windows-only restriction in [ADR 0011](decisions/0011-windows-only-design-refresh.md)): macOS supports EventKit and direct read-only Outlook/Google connections with Keychain storage, and intentionally omits `On this PC` local events and private ICS links.
- All documentation is in English. Changes are reviewed through PRs; protected branches require owner approval.
- Current UI design tokens and layout metrics live in `crates/lightcal/ui/theme.slint` and `crates/lightcal/ui/app.slint`; earlier design canvas boards are retained in `design/` for history (see [the design notes](../design/README.md)).
- Slint is accepted. The additional owner-required features and acceptance criteria are tracked in [Required features](features.md), including calendar selection, event dots, startup, shortcut, signed updates, decorations, and About links.
- Connected calendars stay read-only. On Windows, users can create, edit and delete their own single-day events in the **On this PC** calendar, stored only on this PC; see [ADR 0017](decisions/0017-local-events.md).

## Proposed first release

Target Windows 11 x64 on a Microsoft-supported release at release time. ARM64 and older Windows compatibility require separate validation.

The first release includes a Gregorian month grid, selected date, today highlight, weekday/date display, previous/next month, current-month emphasis, return to today, configurable first weekday and gray weekdays, light/dark/system theme, optional ISO week numbers, keyboard navigation, tray menu, and explicit Quit. It also includes opt-in startup, an optional global shortcut, manual update checking, selection of Windows-exposed calendars, event dots, and About links. The tray icon should display the day of month if legibility testing succeeds; its tooltip includes the full local date and weekday.

Ship English (`en`) as the default regardless of the OS language, with optional German (`de`), Spanish (`es`), French (`fr`), Brazilian Portuguese (`pt-BR`), Russian (`ru`), Ukrainian (`uk`), Japanese (`ja`), Korean (`ko`), and Simplified Chinese (`zh-Hans`) selected in Settings ([ADR 0014](decisions/0014-ten-languages.md)). Persist the choice and apply it to application text, accessible labels, weekday/month names, and date formatting. Keep the system timezone and explicit first-weekday/gray-weekday preferences independent of the UI language. Store strings separately from logic; use English as the fallback for missing/invalid translations. Validate every language before release; right-to-left languages are outside this release scope.

## Tray and taskbar entry points

Both entry points open the same compact calendar: 376 by 456 logical pixels, or 376 by 468 with the Larger date size ([ADR 0012](decisions/0012-date-size.md), updated in the v1.4.0 readability refresh). Settings match the calendar height at 476 by 456 (or 476 by 468 with Larger dates). Removing the expanded agenda does not remove the normal taskbar button.

- Tray clicks and the global shortcut show the calendar, or hide it when the calendar is already open. The taskbar button minimizes and restores the existing native window.
- Escape, Close and the − button after Settings in the calendar header hide the window; its taskbar button returns when the calendar is shown again, and a pinned Lightcal button forwards activation to the running instance. Focus loss does not hide or destroy the window, including when Explorer opens the taskbar context menu.
- A normal launch opens the calendar. `--background` starts quietly in the tray until the first activation. A second launch forwards activation to the running instance.
- Windows DWM receives a rendered calendar bitmap for thumbnail and Peek requests, including while minimized. Settings retain the last available calendar preview. Images preserve aspect ratio and fit DWM's requested bounds.
- Lightcal uses one frameless native window for both views; Slint draws the title bar. On Windows 11 the window asks DWM for rounded corners, which also brings back the system shadow. Windows 10 rejects the request and keeps the previous square, shadowless frame. The settings title bar shows only Close. The native window keeps its minimize and system-menu styles in both views, so taskbar behavior does not change with the view.
- Portable builds use a stable application ID. Installed MSIX builds retain the identity assigned by Windows. Only explicit Quit terminates the process.

See [ADR 0005](decisions/0005-taskbar-calendar-presence.md) for the regression and verification limits.

Windows controls pinning and tray overflow visibility; Lightcal must not promise that it can force either setting. Shortcut identity and reactivation behavior are prototype acceptance criteria.

## Outside the current scope

Remote calendar event editing, multi-day or recurring local events, reminders, `.ics` file import/export, holidays requiring separate downloads, Lightcal-operated cloud synchronization, telemetry, plugins, system clock replacement, and shell injection. Read-only provider connections (Outlook, Google Calendar, private ICS, and Windows calendars; [ADR 0002](decisions/0002-direct-calendars-and-updates.md), [ADR 0008](decisions/0008-google-calendar-and-platform-design.md)), local single-day events ([ADR 0017](decisions/0017-local-events.md)), and manual/signed automatic updates are approved scope.

## Current status

- The [November 1 design refresh](decisions/0011-windows-only-design-refresh.md), [date size options](decisions/0012-date-size.md), [koi pond](decisions/0013-koi-pond.md), [ten languages](decisions/0014-ten-languages.md), [hover follow](decisions/0015-calendar-hover-follow.md), [calendar motion](decisions/0016-calendar-motion.md), [local events](decisions/0017-local-events.md), [macOS support](decisions/0019-macos-support.md), [seasonal winter garland](decisions/0020-winter-garland.md), and the v1.4.0 readability refresh (`IBM Plex Sans`, `376 × 456` / `476 × 456`, one-time thank-you prompt) are implemented.
- [ADR 0018](decisions/0018-multiple-accounts.md) (multiple accounts per provider) is approved but not yet implemented.
- Confirm any expansion beyond the approved providers or Windows x64 / macOS 14+ support with the owner before implementation.
