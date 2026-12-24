# Repository instructions

## Hard invariants

- Keep all repository documentation in English.
- Use feature branches (`feature/<short-description>`) and PRs. Never push directly to `main` or `master`. Do not merge or publish without explicit owner permission.
- The app must use Rust and Slint without a web container (ADR 0001). Obtain owner approval before changing frameworks.
- Keep calendar logic (`crates/calendar-core`) independent of toolkit and platform APIs.
- Target **Windows (x64)** and **macOS 14+ (Intel and Apple Silicon)** ([ADR 0019](docs/decisions/0019-macos-support.md)). macOS supports EventKit and direct read-only Outlook/Google connections with Keychain storage; it intentionally omits `On this PC` local events and private ICS links.
- Approved scope is documented in [docs/features.md](docs/features.md): read-only provider calendars (Outlook, Google, Windows private ICS, optional Windows AppointmentStore, macOS EventKit), Windows local single-day events (`On this PC`), signed updates (Windows Authenticode / macOS Sparkle), opt-in startup/shortcut, About links, and one-time Thank-You prompt. Remote event editing, additional providers, and telemetry require an owner decision.
- Measure resource claims in release builds and label unmeasured targets honestly.
- Use a temporary `LIGHTCAL_DATA_DIR` for tests. Never modify real autostart, registry, Keychain, or user profile state in automated tests.
- Preserve `GPL-3.0-only` licensing and third-party attribution ([THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)). Never commit credentials or signing material.
- Write new scripts for Bun (TypeScript); use PowerShell only for Windows-only tooling.

## Source of truth (read these first, skip archive)

- **Version:** `Cargo.toml` (`[workspace.package].version`) and [CHANGELOG.md](CHANGELOG.md).
- **Current specs:** [docs/README.md](docs/README.md) (top section) -> [docs/features.md](docs/features.md), [docs/architecture.md](docs/architecture.md), [docs/macos.md](docs/macos.md), [docs/windows-installer.md](docs/windows-installer.md), [docs/provider-setup.md](docs/provider-setup.md).
- **Current UI metrics & tokens:** [crates/lightcal/ui/theme.slint](crates/lightcal/ui/theme.slint) and [crates/lightcal/ui/app.slint](crates/lightcal/ui/app.slint) (`376 × 456` / `376 × 468` Calendar, `476 × 456` / `476 × 468` Settings, bundled IBM Plex Sans + OS CJK fallbacks).
- **Historical / non-authoritative:** [docs/archive/](docs/archive/) and [design/canvas/](design/canvas/) are historical references from before the v1.3.2/v1.4.0 refresh — do **not** revert current UI tokens or window sizes to match them.
- **Approved, not implemented yet:** [ADR 0018](docs/decisions/0018-multiple-accounts.md) (multiple accounts per provider). Current code still connects one Google and one Microsoft account (`credentials.dpapi` on Windows / macOS Keychain).
- **Partially applied backlog:** [docs/translation-review.md](docs/translation-review.md).

## Codebase map

- `crates/calendar-core/` — pure calendar arithmetic, month grids, agenda ordering/classification.
- `crates/lightcal/ui/` — Slint views: `app.slint`, `theme.slint`, `controls.slint`, `types.slint`, `calendar.slint`, `settings.slint`, `editor.slint`, `koi.slint`, `garland.slint`, `thanks.slint`.
- `crates/lightcal/src/` — `main.rs` (app loop, controller, CLI), `calendar_view.rs`, `clock.rs` (12/24-hour formatting and parsing), `i18n.rs` + `i18n/failures.rs`, `preferences.rs`, `local_events.rs`, `local_editor.rs`, `secure_store.rs`, `updater.rs`, `installer.rs`, `thanks.rs`, `morse.rs`, `hover_follow.rs`, `month_fade.rs`, `layout_shortcuts.rs`, `snapshot.rs`, `snapshot_render.rs`, `ui_tests.rs`.
- `crates/lightcal/src/calendars/` — Google Calendar, Microsoft Graph, private ICS, loopback OAuth sign-in.
- `crates/lightcal/src/platform/` — `windows/` (Win32/WinRT tray, taskbar, shell, icon, AppointmentStore) and `macos/` (`mod.rs` + `native.m` AppKit/EventKit/Sparkle bridge).

## Checks, snapshots & gotchas

- **Quality gate:** `just check` runs `bun scripts/check-docs.ts` (links, local anchors, whitespace, `THIRD_PARTY_NOTICES.md` lockfile sync), `bun test scripts`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, and `cargo test --workspace --locked`. On macOS, `just check` also enables `--features native-smoke` to match macOS CI.
- **Headless UI proof** (no display, no network): `just snapshots target/snapshots` or `cargo run -p lightcal --locked -- --render-snapshots target/snapshots --scale 2 --filter <substring>`. Use `--filter` during UI iteration to render only matching PNGs.
- **Interactive demo (synthetic events only):** `just run-demo`.
- **macOS nonvisual lifecycle smoke:** `just smoke-macos` (builds `--features native-smoke` and runs `bun scripts/smoke-macos.ts`).
- **Packaging:** `just installer` builds a native macOS DMG or Windows NSIS setup on its respective host. `just release` and Windows signing remain Windows-only; macOS distribution follows [docs/macos.md](docs/macos.md).
- **Gotchas:**
  - `slint` is pinned to `~1.18` (`unstable-winit-030` + `i-slint-backend-testing` patch pin) — upgrading Slint requires re-checking `layout_shortcuts`, the macOS adapter, and the Windows icon workaround test.
  - Motion pixel tests use `lightcal::snapshot::use_test_time()`; calling `advance_test_time()` without starting it panics.
  - Debug builds enable Slint element debug info (`build.rs`) so headless UI tests can query controls by accessible label.
