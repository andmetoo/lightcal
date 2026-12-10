# Lightcal design

> **Historical reference (November 1–4, 2026).** These canvas boards record the [ADR 0011](../docs/decisions/0011-windows-only-design-refresh.md) Windows refresh (`352 × 432` calendar, `448 × 360` settings, Segoe UI) before macOS support ([ADR 0019](../docs/decisions/0019-macos-support.md)), the v1.4.0 readability & tactile refresh (`376 × 456` / `476 × 456`, bundled IBM Plex Sans, warm matte paper tokens), the Thank-You dialog, and the seasonal winter garland ([ADR 0020](../docs/decisions/0020-winter-garland.md)). For current UI tokens, sizes, and typography, use [`crates/lightcal/ui/theme.slint`](../crates/lightcal/ui/theme.slint) and [`crates/lightcal/ui/app.slint`](../crates/lightcal/ui/app.slint) as the source of truth.

## Where it lives

The owner edits the design on the design canvas **Lightcal Refresh**. The
board sources are mirrored in [canvas/](canvas/) so the repository keeps a
reviewable history. They are `.dc.html` design components that need the
canvas runtime to render; they are not application code.

| Canvas page | Boards |
| --- | --- |
| Windows | Calendar (today, event details, dark empty day), settings Calendar / Accounts / App, About, taskbar and tray at 150 %, tray menu |
| States | First run, signing in, private ICS link, needs attention, shortcut conflict, update available |
| Icons | App icon, live tray date in Color and Mono, real-size specimens and two-digit dates |
| Languages | Russian App, Spanish Calendar and Japanese App settings; the open two-column language menu, German Calendar and Simplified Chinese App ([ADR 0014](../docs/decisions/0014-ten-languages.md)) |
| Date size | Calendar at Standard, Large and Larger dates (light and dark), Large at 150 %, and the Settings Calendar tab with the Date size control |
| Local events | [ADR 0017](../docs/decisions/0017-local-events.md) stage 2: the event editor (new, edit with a 24:00 end, validation, the 2,000-event limit), entry points (right-click, **+**, **N**, **Add event**), local event details with Edit and Delete, the in-row delete confirmation, delete-only and unavailable states in the calendar, Settings › Accounts with **On this PC** (with and without an account), every local notice and unavailable state with **Start over** where allowed, the Quit prompt after a failed save, and German and Russian boards |

Every board has a light/dark switch. Calendar boards are interactive: days,
month arrows, Today and agenda rows work. Settings tabs link to each other.

The Slint settings view (`crates/lightcal/ui/settings.slint`) follows the
Settings, States, About and Languages boards. Two additions are not on the
boards: a fourth provider row, **Windows calendars**, for the optional legacy
Windows provider, and on About a **Release notes** link plus a card with the
two automatic-update switches below the links (reached by scrolling).
Account notices map every controller state onto the board patterns: expired
Outlook or Google access and Windows calendar access denied use the amber strip
with one action; offline Outlook, Google query errors, ICS refresh errors and
provider-wide failures use the quiet line; connection errors use the red
message box; a cancelled sign-in is a quiet line with **Try again**.

## Principles

- One compact 352 × 432 calendar (352 × 444 with Larger dates) and one 448 × 360
  settings window.
- [Gray + Teal](palettes/README.md) surfaces and actions; coral only for
  identity and Today.
- Segoe UI Variable from Windows (Text for UI, Display for large headings),
  Segoe UI on Windows 10, Yu Gothic UI for Japanese and Microsoft YaHei UI for Simplified Chinese. Nothing is bundled.
- Only solid fills, rounded rectangles, 1–2 px borders and one clip, so every
  board maps to Slint. Window corners and shadow come from DWM; Mica is
  optional.
- New icon masters are in [assets/icons/canvas](../assets/icons/canvas/).

## History

The October 31 Penpot design is archived as
[lightcalendar-2026-11-01.penpot](archive/lightcalendar-2026-11-01.penpot).
Import it into Penpot to view it. Its automation scripts, manifest and board
exports were removed with ADR 0011. Native application screenshots remain in
[review/](review/):

- [Native Gray + Teal App, dark](review/native-gray-teal-app-dark.png)
- [Native Gray + Teal App, light](review/native-gray-teal-app-light.png)
- [Native Gray + Teal Calendar settings, dark](review/native-gray-teal-calendar-dark.png)
- [Native Windows calendar tray icon, both styles and themes](review/windows-tray-calendar.png)
- [Historical numeral-only experiment](review/windows-date-numerals.png)

These show the app before the refresh is implemented. No performance or
accessibility audit is claimed for the new design.
