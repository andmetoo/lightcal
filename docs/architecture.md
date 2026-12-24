# Architecture

Lightcal targets Windows (x64) and macOS 14+ (Intel and Apple Silicon; [ADR 0019](decisions/0019-macos-support.md)). Direct providers live in `crates/lightcal/src/calendars/`, bounded HTTPS in `net.rs`, Windows DPAPI credential encryption in `secure_store.rs`, macOS Keychain storage in `platform/macos/`, and the Windows signed portable updater in `installer.rs` (macOS uses Sparkle). Calendar arithmetic stays in `calendar-core`; OS timezone and native shell adapters live under `platform/`. Read [setup](provider-setup.md) and [macOS](macos.md) for configuration and desktop acceptance gates.

## Boundaries

Use one process and one desktop GUI event loop. Avoid a server, browser runtime, database, or async runtime unless an actual feature needs one.

Cargo workspace layout:

```text
crates/
  calendar-core/          # Pure calendar calculations, month grids, and agenda state
  lightcal/               # Application lifecycle, UI, preferences, providers, platform adapters
    assets/fonts/         # Bundled IBM Plex Sans (OFL) for Latin and Cyrillic UI locales
    ui/                   # Slint views (selected in ADR 0001)
      app.slint           # AppWindow: Rust-facing properties/callbacks (376×456 / 476×456)
      theme.slint         # Theme & Motion globals: colors, radii, metrics, type scale, font
      controls.slint      # Shared controls (switch, segmented, GridSelect, buttons, FadeIn)
      types.slint         # Structs and enums exchanged with Rust
      calendar.slint      # CalendarView, the compact popup
      settings.slint      # SettingsView: Calendar, Accounts, App, About
      editor.slint        # Local single-day event editor (Windows)
      koi.slint           # Optional koi pond background decoration
      garland.slint       # Seasonal winter garland, snowfall, and snowdrifts (Dec 1 – Mar 1)
      thanks.slint        # Standalone one-time thank-you and quick-share dialog
    src/
      main.rs             # Event loop, controller, CLI (--render-snapshots, --scale, --filter)
      calendar_view.rs    # Formats popup header, shaded bands, and agenda for Slint
      calendars/          # Google Calendar, Microsoft Graph, private ICS, loopback OAuth sign-in
      clock.rs            # 12- and 24-hour time formatting and parsing
      i18n.rs             # Bundled 10-language UI catalogs (+ i18n/failures.rs)
      preferences.rs      # Versioned JSON preferences with atomic writes and recovery
      local_events.rs     # Crash-safe local-events.json store and background writer (Windows)
      local_editor.rs     # Local event validation and editor controller (Windows)
      secure_store.rs     # Windows DPAPI credential store (credentials.dpapi)
      updater.rs          # GitHub Releases check, version policy, event-link allowlist
      installer.rs        # Signed Windows in-place portable updater
      thanks.rs           # One-time thank-you prompt persistence (thanks-prompt.json)
      morse.rs            # International Morse twinkle encoder for WinterGarland
      hover_follow.rs     # Critically damped spring for calendar hover highlight
      month_fade.rs       # Month-change fade controller
      layout_shortcuts.rs # Layout-independent Ctrl shortcuts on non-Latin keyboards
      snapshot.rs         # Headless software renderer, PNG writer, deterministic test clock
      snapshot_render.rs  # Headless UI snapshot suite (--render-snapshots)
      ui_tests.rs         # Headless Slint interaction and pixel regression tests
      native_smoke.rs     # Opt-in macOS native lifecycle smoke diagnostics
      platform/
        windows/          # Win32/WinRT tray, taskbar, shell, icon, clipboard, AppointmentStore
        macos/            # AppKit/EventKit/Keychain/Sparkle Rust adapter + native.m bridge
design/                   # Historical design canvas sources, archived Penpot file, review PNGs
```

`AppWindow` keeps the whole Rust API and forwards data and callbacks to the view components. `AppWindow.dark-mode` is an alias of `Theme.dark`, so every module reads design tokens from `Theme` instead of taking a dark-mode input. Latin and Cyrillic text uses the bundled **IBM Plex Sans** font family (Regular 400, Medium 500, SemiBold 600, Bold 700, SIL OFL 1.1) through `Theme.font-family`, while CJK locales (`ja`, `ko`, `zh-Hans`) use platform CJK system font fallbacks.

Start with these two crates. Split platform crates only when dependencies or ownership justify it. Keep OS calls and toolkit types out of `calendar-core`. The core accepts an explicit current date and first-weekday preference, allowing deterministic tests without changing the real system clock. Occurrences carry local wall-clock start and end minutes, an optional location and an optional provider web link; the core orders a day's agenda and classifies it as past, now or next against an explicit current time.

## State and lifecycle

Application state contains displayed month, selected date, today, preferences, and presentation (initially background, compact calendar, settings, or minimized). Both tray and taskbar restore the same compact calendar. Closing or dismissing minimizes the native window; loss of focus preserves it. Quit releases tray/menu objects and exits. Windows DWM thumbnail and Peek requests use Slint calendar pixels via a subclass attached only to the process-owned window.

Windows-specific work includes stable application identity and shortcut association, visible-window styles for taskbar/Alt-Tab behavior, per-monitor DPI awareness, tray rectangle lookup, focus and activation, and Explorer restart recovery. A single-instance mechanism must be per-user, accept only bounded activation messages, and reject arbitrary commands or file paths. Its exact implementation is selected in the prototype.

Route tray callbacks into the existing event loop. Create platform UI objects on the threads required by their APIs. Never block the UI thread waiting for another process or performing disk writes.

## Time and power

Use local system time for today. Schedule the next local date boundary rather than repainting every second. Recompute after resume, timezone/date changes, and before opening the calendar; days are not always 24 hours. Reconcile on display and taskbar changes. When hidden, do not render or poll for mouse state.

Use logical coordinates for layout and convert physical tray/monitor coordinates explicitly. Clamp to monitor work area. Open in the work-area corner by the tray for the taskbar's edge: bottom-right for a bottom or right taskbar, bottom-left for a left one, top-right for a top one. The edge comes from the shell's report of the primary taskbar, which other monitors' taskbars share; a monitor without a taskbar keeps the bottom-right corner, and the auto-hidden taskbar on that monitor's edge (`ABM_GETAUTOHIDEBAREX`) is kept clear at its own size. A monitor counts as having a taskbar when it holds the primary one or taskbars show on all displays (`MMTaskbarEnabled`); with auto-hide on, such a monitor whose own bar is not reported still takes the shared edge. When Explorer is missing, does not answer a 200 ms probe or gives no report, it is not asked again for 2 s; meanwhile its last report for the monitor stands in while it still fits the work area (its edge keeps a strip, or no edge does). Otherwise, such as right after sign-in or right after the taskbar moved, the widest strip the work area leaves is taken for the taskbar. The monitor holding the primary taskbar is the one under the bar's inner edge, which an auto-hidden bar keeps on screen. The shell's report is remembered per monitor until a display or setting change, Explorer restarting (`TaskbarCreated`) or the window hiding, so a view switch does not wait on Explorer. An open window is anchored again 100 ms after the last of a burst of display and setting changes, such as the taskbar moving, and is left alone when already in place. If Windows cannot supply the tray rectangle, use the invocation point or active-monitor work area as a documented fallback. Reposition after DPI or monitor changes; never restore a window off screen.

## Preferences and diagnostics

Store a small versioned JSON preferences file in the OS per-user application configuration directory. Final folder/bundle identifiers are decided before the first installer. No SQLite is needed for these preferences.

Write via a temporary file and platform-appropriate atomic replacement, retaining a last-known-good copy. On malformed or unsupported newer preferences, start with safe defaults, inform the user, and preserve the original instead of overwriting it. Log write failures without freezing or closing the calendar.

`LIGHTCAL_DATA_DIR` redirects all application-owned writable data in development and tests. Autostart, registry/shortcut changes, and real profile writes are disabled in automated tests unless explicitly exercised in an isolated profile. Logs are opt-in, bounded, and contain no personal calendar data. No telemetry is permitted. Explicit update checks may contact GitHub; About links open only on user action.

## Localization

Use bundled message catalogs for `en`, `de`, `es`, `fr`, `pt-BR`, `ru`, `uk`, `ja`, `ko`, and `zh-Hans`, with English as the initial and fallback language. Keep locale identifiers in preferences and message keys in code; localize in the presentation layer, including tray/menu strings and accessibility announcements. Use the selected locale for month/weekday names, date patterns, and event-count plurals. Never translate provider/user event data. A language change rebuilds presentation strings without re-querying or altering the calendar domain state. Use bundled IBM Plex Sans for Latin and Cyrillic scripts, installed CJK system font fallbacks (such as Microsoft YaHei UI for Simplified Chinese on Windows or Hiragino/Apple SD Gothic/PingFang on macOS), and test glyph coverage; no remote font requests. Preserve system timezone and user-chosen weekday settings across language changes.

## Calendar provider, shortcut, and update checking

Follow [Required features](features.md). Keep provider enumeration and bounded occurrence queries behind a Windows adapter. The provider feasibility probe precedes final installer/package selection. Windows appointment-store access does not imply access to every Outlook calendar. Use read-only APIs and explicit user connection; store selected opaque calendar IDs separately from labels. Query the visible date range, cancel obsolete requests when navigating, and never block calendar opening on provider work. Cache only bounded data in memory initially; keep stale/loading/error distinct from a confirmed absence of events. Do not persist provider event titles or credentials without another design decision. Events the user creates are the one exception ([ADR 0017](decisions/0017-local-events.md)): they are stored in `local-events.json` in the data directory, kept in their own in-memory store apart from the provider snapshot, and merged only when the UI builds the calendar list, dots and agenda. Its writer runs off the UI thread; the only wait on it is a bounded 1 s at session end.

Represent event occurrences with source ID, event ID, calendar color, timezone-aware boundaries, and all-day semantics. Map them into displayed local dates in the domain layer, deduplicating per source/event/occurrence. Changes to source selection invalidate dot counts. Tests use a synthetic provider, never the user's live calendars.

Store gray-weekday selection as a weekday set; retain a separate first-weekday preference. A platform shortcut adapter registers only an explicitly configured combination and posts activation into the existing GUI loop. Startup registration and shortcut binding need rollback/error behavior; preferences must not claim registration succeeded when it failed.

The update checker sends bounded HTTPS requests to GitHub release metadata manually from Settings/About and on a daily background schedule enabled by default (toggleable in About; on macOS, Sparkle owns the scheduled check). Compare stable semantic versions, exclude drafts/prereleases, preserve OS TLS validation, and handle timeout/rate-limit/offline states. Accept release-page links only from the expected repository on `github.com`. Opt-in automatic update installation requires signed verification: pinned Authenticode on Windows (`installer.rs`, [ADR 0002](decisions/0002-direct-calendars-and-updates.md)) and Ed25519 Sparkle + Apple notarization on macOS ([ADR 0019](decisions/0019-macos-support.md)). Document GitHub's receipt of normal connection metadata in the release privacy statement.
