#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use calendar_core::{is_winter_garland_season, CalendarState, LocalDate, Weekday};
use chrono::{Datelike, Timelike};
use lightcal::clock::format_clock;
use lightcal::i18n::{
    catalog, format_active_calendars_heading, format_calendar_count, format_date_line,
    format_event_count, format_month_year, format_sync_status, format_update_status, weekday_short,
};
#[cfg(target_os = "macos")]
use lightcal::platform::macos::{
    bring_to_foreground, query_calendar_provider, system_prefers_dark_mode, ShortcutManager,
    SingleInstance, SingleInstanceGuard, StartupManager,
};
#[cfg(windows)]
use lightcal::platform::windows::taskbar::{IconPixels, WindowIcon};
#[cfg(not(target_os = "macos"))]
use lightcal::platform::windows::{
    bring_to_foreground, primary_tray_area, query_calendar_provider, system_prefers_dark_mode,
    ShortcutManager, SingleInstance, SingleInstanceGuard, StartupManager,
};
#[cfg(windows)]
use lightcal::platform::windows::{icon::native_small_icon_size, render_squircle_icon_generic};
use lightcal::platform::ProviderSnapshot;
use lightcal::preferences::{
    CalendarDecoration as PrefCalendarDecoration, DateSize, LocaleCode, Preferences,
    PreferencesStore, ThemePreference, TimeFormat, TrayIconMode,
};
mod accounts_ui;
mod calendar_view;
mod event_colors;
mod hover_follow;
mod local_editor;
mod month_fade;
#[cfg(all(target_os = "macos", feature = "native-smoke"))]
mod native_smoke;
mod snapshot_render;
#[cfg(test)]
mod ui_tests;
use accounts_ui::{
    build_legacy_add_prompt, build_storage_card, parse_account_card_id, resolve_card_collapsed,
    sources_for_account, AccountEntry, CardInlineNotice, PendingLegacyConfirm, StorageStartOver,
};
use event_colors::mark_color;
use snapshot_render::render_snapshots_to_dir;

use lightcal::secure_store::RefreshProvider;
use lightcal::updater::{is_allowed_external_link, UpdateCheckState};
static SIGN_IN_GATE: lightcal::calendars::sign_in::SignInGate =
    lightcal::calendars::sign_in::SignInGate::new();

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ActiveSignIn {
    None,
    Add(RefreshProvider),
    Reconnect {
        provider: RefreshProvider,
        key: String,
    },
}

impl ActiveSignIn {
    pub(crate) fn provider(&self) -> Option<RefreshProvider> {
        match self {
            Self::None => None,
            Self::Add(p) | Self::Reconnect { provider: p, .. } => Some(*p),
        }
    }
}
#[cfg(not(target_os = "macos"))]
use slint::PhysicalPosition;
use slint::{ComponentHandle, LogicalSize, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::env;
use std::path::Path;
use std::rc::Rc;

slint::include_modules!();

/// Picks the UI font for the language: bundled IBM Plex Sans for all Latin and Cyrillic
/// locales across Windows and macOS, with native CJK system faces for Chinese, Japanese,
/// and Korean so every script renders cleanly without bloating the binary.
pub(crate) fn apply_system_font(ui: &AppWindow, locale: LocaleCode) {
    let family = if cfg!(target_os = "macos") {
        match locale {
            LocaleCode::ZhHans => "PingFang SC",
            LocaleCode::Ja => "Hiragino Sans",
            LocaleCode::Ko => "Apple SD Gothic Neo",
            _ => "IBM Plex Sans",
        }
    } else {
        language_font(locale).unwrap_or("IBM Plex Sans")
    };
    let theme = ui.global::<Theme>();
    if theme.get_font_family() != family {
        theme.set_font_family(family.into());
    }
}

/// The font a language needs instead of the UI font, also used for its language-menu entry.
fn language_font(locale: LocaleCode) -> Option<&'static str> {
    (locale == LocaleCode::ZhHans && yahei_installed()).then_some("Microsoft YaHei UI")
}

#[cfg(windows)]
fn yahei_installed() -> bool {
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| system_font_file_exists("msyh.ttc"))
}

#[cfg(windows)]
fn system_font_file_exists(file: &str) -> bool {
    lightcal::platform::windows::system_fonts_dir().is_some_and(|fonts| fonts.join(file).is_file())
}

#[cfg(not(windows))]
fn yahei_installed() -> bool {
    false
}

pub(crate) struct AppController {
    pub(crate) store: PreferencesStore,
    pub(crate) prefs: Preferences,
    pub(crate) cal_state: CalendarState,
    /// What the calendar shows: the provider calendars plus the local calendar
    /// ([ADR 0017](../../docs/decisions/0017-local-events.md)). Rebuilt by
    /// `set_remote_snapshot` and `refresh_local_view`.
    pub(crate) provider: ProviderSnapshot,
    /// Provider calendars as last loaded, without local events. Provider status comes
    /// from here only.
    pub(crate) remote: ProviderSnapshot,
    /// Events the user created, held apart from the providers.
    pub(crate) local: lightcal::local_events::LocalEvents,
    /// Writes local events off the UI thread; `None` in demo mode, snapshots and tests.
    pub(crate) local_writer: Option<lightcal::local_events::Writer>,
    /// The local event editor while it is open.
    pub(crate) editor: Option<local_editor::EditorState>,
    /// Shown in place of the editor when local events cannot be added.
    pub(crate) editor_panel: Option<local_editor::EditorPanel>,
    /// The last local event write failed with this message; cleared by a later save.
    pub(crate) local_save_error: Option<String>,
    /// Start over in Settings › Accounts: asking, running or failed.
    pub(crate) start_over: local_editor::StartOver,
    /// Calendars demo mode selected for its samples. They are in the selection while
    /// Lightcal runs but never saved (`persist`); empty outside demo mode.
    pub(crate) demo_shown: std::collections::BTreeSet<String>,
    pub(crate) provider_request: u64,
    pub(crate) connection_busy: bool,
    pub(crate) connection_message: lightcal::i18n::CalendarError,
    pub(crate) connection_retryable: bool,
    /// Preferences recovery warning; shown on the General tab until dismissed.
    pub(crate) startup_warning: String,
    /// Connected Outlook and Google accounts in list order (ADR 0018).
    pub(crate) accounts: Vec<AccountEntry>,
    pub(crate) provider_loading: bool,
    /// Account list saved while a load checks them so cards do not flicker.
    pub(crate) accounts_before_check: Option<Vec<AccountEntry>>,
    /// Manual expand/collapse choices keyed by card ID (`account:outlook:{key}`, `account:google:{key}`, `ics:{id}`, `windows`).
    pub(crate) card_expanded: std::collections::BTreeMap<String, bool>,
    pub(crate) install_busy: bool,
    pub(crate) install_status: String,
    pub(crate) startup_mgr: StartupManager,
    pub(crate) shortcut_mgr: ShortcutManager,
    pub(crate) shortcut_error: String,
    pub(crate) startup_error: String,
    pub(crate) conflicting_shortcut: Option<String>,
    pub(crate) update_state: UpdateCheckState,
    pub(crate) settings_open: bool,
    pub(crate) settings_tab: i32,
    #[cfg(windows)]
    pub(crate) tray_icon: Option<tray_icon::TrayIcon>,
    /// Tray menu items, relabeled when the language changes.
    #[cfg(windows)]
    pub(crate) tray_menu: TrayMenuItems,
    pub(crate) calendars_access_denied: bool,
    pub(crate) calendars_is_empty: bool,
    pub(crate) add_account_open: bool,
    pub(crate) ics_dialog_open: bool,
    pub(crate) sign_in_cancelled: bool,
    pub(crate) active_sign_in: ActiveSignIn,
    pub(crate) held_account: Option<AccountEntry>,
    pub(crate) storage_issue: Option<lightcal::calendars::StorageIssue>,
    /// Process-local count of DPAPI/Keychain decryption failures (1st: Try now; 2nd+: Start over).
    pub(crate) decrypt_failures_in_process: u32,
    pub(crate) storage_start_over: StorageStartOver,
    /// Sign-ins waiting for Keep / Cancel, at most one per card.
    pub(crate) pending_legacy_confirms: Vec<PendingLegacyConfirm>,
    pub(crate) pending_legacy_add_choice: Option<RefreshProvider>,
    pub(crate) ics_feed_errors: std::collections::BTreeMap<String, String>,
    /// Persistent one-time state for the Thank-You dialog; `None` in demo mode, snapshots, and ordinary tests.
    pub(crate) thanks_store: Option<lightcal::thanks::ThanksStore>,
    /// Calendar popup agenda: expanded and copied events.
    pub(crate) agenda: calendar_view::AgendaUiState,
    /// When calendars last loaded successfully; drives "Updated … ago" in Accounts.
    pub(crate) last_refreshed: Option<chrono::DateTime<chrono::Local>>,
    /// Whether the popup is on screen right now, so header changes animate. The app reads
    /// the native window (`popup_on_screen`); snapshots and tests pass a fixed answer so
    /// process-wide native state cannot leak between them.
    pub(crate) on_screen: fn() -> bool,
    /// Windows Animation effects (ADR 0016). The app reads the system setting; snapshots
    /// and tests pass a fixed answer.
    pub(crate) animation_effects: fn() -> bool,
}

thread_local! {
    /// Last browser sign-in address, for "Open browser again" while signing in.
    static LAST_SIGN_IN_URL: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn remember_sign_in_url(url: &str) {
    LAST_SIGN_IN_URL.with(|slot| *slot.borrow_mut() = Some(url.to_string()));
}

/// Forgets the consent address so "Open browser again" never reopens an old sign-in.
fn forget_sign_in_url() {
    LAST_SIGN_IN_URL.with(|slot| *slot.borrow_mut() = None);
}

/// Builds a normalized shortcut ("Ctrl + Alt + K") from a recorded key press.
/// Returns `None` for keys Lightcal cannot register or presses without Ctrl, Alt or Win.
#[cfg(test)]
fn shortcut_from_key(text: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> Option<String> {
    shortcut_from_press(None, text, ctrl, alt, shift, meta)
}

/// The main key held down right now (A–Z, 0–9, F1–F12, Space), read from the keyboard
/// state. Unlike the produced text it does not change with Ctrl, Shift or the layout:
/// Ctrl+M and Enter both type "\r", and Shift+2 types "@" on a US layout.
#[cfg(windows)]
fn pressed_main_key() -> Option<String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: GetAsyncKeyState only reads the current key state.
    let down = |vk: i32| (unsafe { GetAsyncKeyState(vk) } as u16) & 0x8000 != 0;
    (b'A'..=b'Z')
        .chain(b'0'..=b'9')
        .find(|&vk| down(i32::from(vk)))
        .map(|vk| char::from(vk).to_string())
        .or_else(|| (1..=12).find(|n| down(0x6F + n)).map(|n| format!("F{n}")))
        .or_else(|| down(0x20).then(|| "Space".to_string()))
}

/// Like [`shortcut_from_key`], but `pressed` (from [`pressed_main_key`]) wins over the text.
fn shortcut_from_press(
    pressed: Option<&str>,
    text: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
) -> Option<String> {
    if !(ctrl || alt || meta) {
        return None;
    }
    if let Some(key) = pressed {
        return Some(shortcut_label(key.to_string(), ctrl, alt, shift, meta));
    }
    let mut chars = text.chars();
    let first = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let function_keys = [
        slint::platform::Key::F1,
        slint::platform::Key::F2,
        slint::platform::Key::F3,
        slint::platform::Key::F4,
        slint::platform::Key::F5,
        slint::platform::Key::F6,
        slint::platform::Key::F7,
        slint::platform::Key::F8,
        slint::platform::Key::F9,
        slint::platform::Key::F10,
        slint::platform::Key::F11,
        slint::platform::Key::F12,
    ];
    let key = if let Some(index) = function_keys.iter().position(|k| char::from(*k) == first) {
        format!("F{}", index + 1)
    } else if first == ' ' {
        "Space".to_string()
    } else if matches!(first, '\u{8}' | '\t' | '\n' | '\r') {
        // Backspace, Tab and Enter share codes with Ctrl+H/I/J/M; never guess a letter.
        return None;
    } else if ('\u{1}'..='\u{1a}').contains(&first) {
        // Ctrl+letter can arrive as an ASCII control character.
        char::from(b'A' + (first as u8) - 1).to_string()
    } else if first.is_ascii_alphanumeric() {
        first.to_ascii_uppercase().to_string()
    } else {
        return None;
    };
    Some(shortcut_label(key, ctrl, alt, shift, meta))
}

fn shortcut_label(key: String, ctrl: bool, alt: bool, shift: bool, meta: bool) -> String {
    let mut parts = Vec::new();
    if ctrl {
        parts.push("Ctrl".to_string());
    }
    if alt {
        parts.push("Alt".to_string());
    }
    if shift {
        parts.push("Shift".to_string());
    }
    if meta {
        parts.push("Win".to_string());
    }
    parts.push(key);
    parts.join(" + ")
}

/// Renders one canonical shortcut token as a platform-native keycap label.
fn display_shortcut_key(token: &str, macos: bool) -> &str {
    if !macos {
        return token;
    }
    match token {
        "Ctrl" => "⌃",
        "Alt" => "⌥",
        "Shift" => "⇧",
        "Win" => "⌘",
        other => other,
    }
}

/// Formats a stored canonical shortcut string for user-facing error text.
fn format_shortcut_for_display(shortcut: &str, macos: bool) -> String {
    if !macos {
        return shortcut.to_string();
    }
    shortcut
        .split(" + ")
        .map(|part| display_shortcut_key(part, true))
        .collect::<Vec<_>>()
        .join("")
}

/// Registers `candidate`; on failure the previous binding stays and the conflict is shown.
fn apply_shortcut(c: &mut AppController, candidate: &str) {
    match c.shortcut_mgr.bind(Some(candidate)) {
        Ok(bound) => {
            c.prefs.global_shortcut = bound;
            c.shortcut_error.clear();
            c.conflicting_shortcut = None;
            c.persist();
        }
        Err(err) => {
            // ShortcutManager restores the previous registration itself.
            c.shortcut_error = err;
            c.conflicting_shortcut = Some(candidate.to_string());
        }
    }
}

/// A display name for a one-field ICS subscription: the address host.
fn ics_name_from_address(address: &str) -> String {
    let trimmed = address.trim();
    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let host = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default();
    let host = host.split(':').next().unwrap_or_default();
    if host.is_empty() {
        "Calendar".to_string()
    } else {
        host.chars().take(100).collect()
    }
}

/// Whether a provider error reads as a network problem, for the account card's offline
/// glyph. Matches whole words, so "reconnect" or "disconnected" do not count. Network
/// failures reach the cards as the fixed English messages in `lightcal::net` (provider
/// diagnostics stay locale independent), so classification is independent of the
/// translated message rendered on the card.
fn looks_offline(error: &str) -> bool {
    let lower = error.to_lowercase();
    lower.contains("timed out")
        || lower.split(|c: char| !c.is_alphanumeric()).any(|word| {
            matches!(
                word,
                "network" | "offline" | "dns" | "connect" | "connection" | "connectivity"
            )
        })
}

fn skipped_google_events(locale: LocaleCode, count: usize) -> String {
    match locale {
        LocaleCode::Ru => format!("Не прочитано событий Google: {count}"),
        LocaleCode::Es => format!("Eventos de Google no leídos: {count}"),
        LocaleCode::Ja => format!("読み取れなかった Google の予定: {count}"),
        LocaleCode::En => format!("Google events not read: {count}"),
        LocaleCode::De => format!("Nicht gelesene Google-Termine: {count}"),
        LocaleCode::Fr => format!("Événements Google non lus\u{a0}: {count}"),
        LocaleCode::PtBr => format!("Eventos do Google não lidos: {count}"),
        LocaleCode::Uk => format!("Не прочитано подій Google: {count}"),
        LocaleCode::ZhHans => format!("未能读取的 Google 事件：{count}"),
        LocaleCode::Ko => format!("읽지 못한 Google 일정: {count}"),
    }
}

fn google_status_line(
    locale: LocaleCode,
    connected: bool,
    needs_signin: bool,
    label: &str,
    error: &str,
) -> String {
    let connected_text = match locale {
        LocaleCode::Ru => "Google подключён",
        LocaleCode::Es => "Google conectado",
        LocaleCode::Ja => "Google に接続済み",
        LocaleCode::En => "Google connected",
        LocaleCode::De => "Google verbunden",
        LocaleCode::Fr => "Google connecté",
        LocaleCode::PtBr => "Google conectado",
        LocaleCode::Uk => "Google під’єднано",
        LocaleCode::ZhHans => "Google 已连接",
        LocaleCode::Ko => "Google 연결됨",
    };
    let expired = match locale {
        LocaleCode::Ru => "Сеанс Google истёк — войдите повторно",
        LocaleCode::Es => "La sesión de Google caducó; vuelve a iniciar sesión",
        LocaleCode::Ja => "Google のセッションが切れました。再度サインインしてください",
        LocaleCode::En => "Google session expired — sign in again",
        LocaleCode::De => "Google-Sitzung abgelaufen – bitte erneut anmelden",
        LocaleCode::Fr => "La session Google a expiré — reconnectez-vous",
        LocaleCode::PtBr => "A sessão do Google expirou — entre novamente",
        LocaleCode::Uk => "Сеанс Google завершився — увійдіть знову",
        LocaleCode::ZhHans => "Google 会话已过期，请重新登录",
        LocaleCode::Ko => "Google 세션이 만료되었습니다. 다시 로그인하세요",
    };
    if needs_signin {
        expired.into()
    } else if connected && !error.is_empty() {
        let base = if label.is_empty() {
            connected_text.to_string()
        } else {
            format!("{connected_text} · {label}")
        };
        format!("{base} — {error}")
    } else if !error.is_empty() {
        error.to_string()
    } else if connected && !label.is_empty() {
        format!("{connected_text} · {label}")
    } else if connected {
        connected_text.into()
    } else {
        String::new()
    }
}

/// Calendar sources by provider, as Settings lists them.
#[derive(Default)]
struct SourceGroups {
    outlook: Vec<CalendarSourceItem>,
    google: Vec<CalendarSourceItem>,
    ics: Vec<CalendarSourceItem>,
    windows: Vec<CalendarSourceItem>,
}

fn split_sources(items: &[CalendarSourceItem]) -> SourceGroups {
    let mut groups = SourceGroups::default();
    for item in items {
        let group = if item.id.starts_with("graph:") {
            &mut groups.outlook
        } else if item.id.starts_with("google:") {
            &mut groups.google
        } else if item.id.starts_with("ics:") {
            &mut groups.ics
        } else {
            &mut groups.windows
        };
        group.push(item.clone());
    }
    groups
}

fn current_local_date() -> LocalDate {
    let now = chrono::Local::now().date_naive();
    LocalDate::new(now.year(), now.month() as u8, now.day() as u8)
        .unwrap_or_else(|| LocalDate::new(2026, 10, 29).unwrap())
}

fn resolve_dark_mode(theme: ThemePreference) -> bool {
    match theme {
        ThemePreference::Dark => true,
        ThemePreference::Light => false,
        ThemePreference::System => system_prefers_dark_mode(),
    }
}

fn target_logical_size(settings_open: bool, calendar_height: f32) -> (f32, f32) {
    if settings_open {
        (476.0, calendar_height)
    } else {
        (376.0, calendar_height)
    }
}

impl From<DateSize> for CalendarDateSize {
    fn from(size: DateSize) -> Self {
        match size {
            DateSize::Standard => Self::Standard,
            DateSize::Large => Self::Large,
            DateSize::Larger => Self::Larger,
        }
    }
}

impl From<CalendarDateSize> for DateSize {
    fn from(size: CalendarDateSize) -> Self {
        match size {
            CalendarDateSize::Standard => Self::Standard,
            CalendarDateSize::Large => Self::Large,
            CalendarDateSize::Larger => Self::Larger,
        }
    }
}

impl From<PrefCalendarDecoration> for CalendarDecoration {
    fn from(decoration: PrefCalendarDecoration) -> Self {
        match decoration {
            PrefCalendarDecoration::None => Self::None,
            PrefCalendarDecoration::Koi => Self::Koi,
            PrefCalendarDecoration::Garland => Self::Garland,
        }
    }
}

impl From<CalendarDecoration> for PrefCalendarDecoration {
    fn from(decoration: CalendarDecoration) -> Self {
        match decoration {
            CalendarDecoration::None => Self::None,
            CalendarDecoration::Koi => Self::Koi,
            CalendarDecoration::Garland => Self::Garland,
        }
    }
}

/// Settings › Calendar › Decoration: store the choice and refresh the UI. Shared with the
/// headless test so it exercises the production handler.
fn wire_decoration(ui: &AppWindow, ctrl: &Rc<RefCell<AppController>>) {
    let ctrl = Rc::clone(ctrl);
    let ui_weak = ui.as_weak();
    ui.on_select_decoration(move |choice| {
        let choice: PrefCalendarDecoration = choice.into();
        let mut c = ctrl.borrow_mut();
        if choice == c.prefs.effective_decoration(c.cal_state.today) {
            return;
        }
        c.prefs.set_decoration(choice);
        c.persist();
        if let Some(w) = ui_weak.upgrade() {
            c.sync_to_ui(&w);
        }
    });
}

/// The koi clock wraps every 960 s, a whole number of every koi loop and tail beat in
/// ui/koi.slint, so the wrap is seamless and the f32 clock never loses precision.
const KOI_CLOCK_WRAP_SECS: f64 = 960.0;
/// 31.25 ms (32 frames a second) is two ticks of Windows' default 15.625 ms timer, so
/// frames stay evenly spaced even where the timer wait is not high resolution.
const KOI_FRAME: std::time::Duration = std::time::Duration::from_micros(31_250);
/// While the koi swim, the window is checked again every 16th frame (twice a second):
/// visibility changes slowly and each check costs a dozen system calls.
const KOI_CHECK_EVERY: u32 = 16;

thread_local! {
    static KOI_TIMER: slint::Timer = slint::Timer::default();
    static KOI_EPOCH: std::time::Instant = std::time::Instant::now();
    static KOI_FRAMES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Whether other apps' window changes are being watched for the koi.
    static KOI_WATCHING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What the koi clock does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KoiPace {
    /// Pond off, settings open, or the popup hidden or minimized: nothing runs. Showing,
    /// restoring or closing settings wakes the koi.
    Off,
    /// On screen but unseen (display off, locked, cloaked, covered) or Animation effects
    /// off: the koi hold still with no timer. Window, session, display and setting changes
    /// wake them.
    Watch,
    Swim,
}

fn koi_pace(active: bool, settings_open: bool, view: lightcal::platform::WindowView) -> KoiPace {
    if !active || settings_open || !view.on_screen {
        KoiPace::Off
    } else if view.seen && view.animation_effects {
        KoiPace::Swim
    } else {
        KoiPace::Watch
    }
}

/// Pond/garland time now, updating `koi-clock` and, when Snow is active, the Morse channels.
fn set_decoration_clock(ui: &AppWindow, secs: f64, animate: bool) {
    ui.set_koi_clock((secs % KOI_CLOCK_WRAP_SECS) as f32);
    if !ui.get_show_garland() {
        return;
    }
    let [a, b, c] = if animate {
        lightcal::morse::winter_morse_channels(secs)
    } else {
        [1.0, 1.0, 1.0]
    };
    ui.set_garland_morse_a(a);
    ui.set_garland_morse_b(b);
    ui.set_garland_morse_c(c);
}

/// Pond time now, from one epoch, so the koi carry on where real time puts them.
fn set_koi_clock_now(ui: &AppWindow) {
    let secs = KOI_EPOCH.with(|epoch| epoch.elapsed().as_secs_f64());
    set_decoration_clock(ui, secs, ui.get_garland_twinkle());
}

/// Re-checks the koi against the native window as it is now.
fn wake_koi(ui: &AppWindow) {
    wake_koi_with(ui, lightcal::platform::main_window_view());
}

/// Sets the koi from this window view: Swim runs the frame timer, Watch stops it and
/// listens for other windows changing, Off stops both.
fn wake_koi_with(ui: &AppWindow, view: lightcal::platform::WindowView) {
    let active = ui.get_show_koi() || ui.get_show_garland();
    ui.set_garland_twinkle(view.animation_effects);
    if !view.animation_effects {
        ui.set_garland_morse_a(1.0);
        ui.set_garland_morse_b(1.0);
        ui.set_garland_morse_c(1.0);
    }
    let pace = koi_pace(active, ui.get_settings_open(), view);
    watch_koi_window_changes(ui, pace == KoiPace::Watch);
    if pace != KoiPace::Swim {
        KOI_TIMER.with(|timer| timer.stop());
        return;
    }
    // Also before the first frame, so it never shows the pose the koi stopped in.
    set_koi_clock_now(ui);
    KOI_TIMER.with(|timer| {
        if timer.running() {
            return;
        }
        KOI_FRAMES.with(|frames| frames.set(0));
        let ui_weak = ui.as_weak();
        timer.start(slint::TimerMode::Repeated, KOI_FRAME, move || {
            if let Some(ui) = ui_weak.upgrade() {
                koi_frame(&ui);
            }
        });
    });
}

/// One koi frame: advance the clock, and every `KOI_CHECK_EVERY` frames check the window.
fn koi_frame(ui: &AppWindow) {
    let frame = KOI_FRAMES.with(|frames| {
        let next = frames.get().wrapping_add(1);
        frames.set(next);
        next
    });
    let active = ui.get_show_koi() || ui.get_show_garland();
    if frame.is_multiple_of(KOI_CHECK_EVERY) || !active || ui.get_settings_open() {
        wake_koi(ui);
    } else {
        set_koi_clock_now(ui);
    }
}

/// Starts or stops listening for other apps' windows changing, which is how covered koi
/// learn that they may swim again.
fn watch_koi_window_changes(ui: &AppWindow, watch: bool) {
    if KOI_WATCHING.with(|watching| watching.replace(watch)) == watch {
        return;
    }
    if !watch {
        lightcal::platform::stop_watching_window_changes();
        return;
    }
    let ui_weak = ui.as_weak();
    lightcal::platform::watch_window_changes(move || {
        // Deferred out of the event callback, which may stop this watch.
        let ui_weak = ui_weak.clone();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(ui) = ui_weak.upgrade() {
                wake_koi(&ui);
            }
        });
    });
}

/// Settings › Calendar › Date size: store the choice, refresh the UI, and resize the open
/// window when the calendar height changes. Shared with the headless test so it exercises the
/// production handler.
fn wire_date_size(ui: &AppWindow, ctrl: &Rc<RefCell<AppController>>, resize: fn(&AppWindow, bool)) {
    let ctrl = Rc::clone(ctrl);
    let ui_weak = ui.as_weak();
    ui.on_select_date_size(move |size| {
        let mut c = ctrl.borrow_mut();
        c.select_date_size(size.into());
        if let Some(w) = ui_weak.upgrade() {
            let settings_open = c.settings_open;
            c.sync_to_ui(&w);
            resize(&w, settings_open);
        }
    });
}

impl AppController {
    /// Native stores are connected as a whole; removing a source turns that
    /// connection off without entering a remote credential-editing worker.
    fn disconnect_native_source(&mut self, id: &str) -> bool {
        if !id.starts_with("win:") && !id.starts_with("mac:") {
            return false;
        }
        self.turn_off_native_calendars();
        true
    }

    /// Disconnects the Windows or macOS calendar store as a whole.
    fn turn_off_native_calendars(&mut self) {
        self.prefs.windows_calendars_enabled = false;
        self.persist();
    }

    /// The sign-in waiting for Keep / Cancel on this card, if any.
    fn pending_confirm(
        &self,
        provider: RefreshProvider,
        key: &str,
    ) -> Option<&PendingLegacyConfirm> {
        self.pending_legacy_confirms
            .iter()
            .find(|p| p.provider == provider && p.key == key)
    }

    /// Replaces only this card's waiting sign-in; another card may have its own question open.
    fn set_pending_confirm(&mut self, pending: PendingLegacyConfirm) {
        self.clear_pending_confirm(pending.provider, &pending.key);
        self.pending_legacy_confirms.push(pending);
    }

    fn clear_pending_confirm(&mut self, provider: RefreshProvider, key: &str) {
        self.pending_legacy_confirms
            .retain(|p| !(p.provider == provider && p.key == key));
    }

    /// Shows Settings on `tab`.
    pub(crate) fn open_settings_tab(&mut self, tab: i32) {
        self.settings_open = true;
        self.settings_tab = tab;
    }

    /// Leaves Settings for the calendar.
    pub(crate) fn close_settings(&mut self) {
        self.settings_open = false;
    }
}

fn wire_startup_setting(
    ui: &AppWindow,
    ctrl: &Rc<RefCell<AppController>>,
    change: fn(&StartupManager, bool, &Path) -> Result<(), String>,
) {
    let ctrl = Rc::clone(ctrl);
    let ui_weak = ui.as_weak();
    ui.on_toggle_start_with_windows(move || {
        let mut c = ctrl.borrow_mut();
        let desired = !c.prefs.start_with_windows;
        let exe = env::current_exe().unwrap_or_default();
        match change(&c.startup_mgr, desired, &exe) {
            Ok(()) => {
                c.prefs.start_with_windows = desired;
                c.startup_error.clear();
                c.persist();
            }
            Err(err) => {
                c.startup_error = if err.is_empty() {
                    "Startup registration failed".into()
                } else {
                    err
                };
            }
        }
        if let Some(w) = ui_weak.upgrade() {
            c.sync_to_ui(&w);
        }
    });
}

fn start_provider_add(
    weak: &slint::Weak<AppWindow>,
    ctrl: &Rc<RefCell<AppController>>,
    provider: RefreshProvider,
    use_synthetic: bool,
    bypass_legacy_prompt: bool,
) {
    let (count, has_expired_legacy, client_id, client_secret, storage_blocked) = {
        let c = ctrl.borrow();
        let count = c.accounts.iter().filter(|a| a.provider == provider).count();
        let has_expired_legacy = c
            .accounts
            .iter()
            .any(|a| a.provider == provider && a.is_expired_without_id());
        let (cid, csec) = match provider {
            RefreshProvider::Microsoft => (c.prefs.microsoft_client_id.clone(), String::new()),
            RefreshProvider::Google => (
                c.prefs.google_client_id.clone(),
                c.prefs.google_client_secret.clone(),
            ),
        };
        (
            count,
            has_expired_legacy,
            cid,
            csec,
            c.storage_issue.is_some(),
        )
    };
    if storage_blocked {
        return;
    }
    if count >= lightcal::calendars::MAX_ACCOUNTS_PER_PROVIDER {
        with_active_controller(weak, |c, w| {
            c.connection_message = lightcal::i18n::CalendarFailure::AccountLimit.into();
            c.connection_retryable = false;
            c.sync_to_ui(w);
        });
        return;
    }
    if !bypass_legacy_prompt && has_expired_legacy {
        with_active_controller(weak, |c, w| {
            c.pending_legacy_add_choice = Some(provider);
            c.add_account_open = true;
            c.sync_to_ui(w);
        });
        return;
    }
    match provider {
        RefreshProvider::Microsoft => {
            if !lightcal::calendars::microsoft::valid_client_id(&client_id) {
                with_active_controller(weak, |c, w| {
                    c.add_account_open = false;
                    c.connection_message =
                        lightcal::i18n::CalendarFailure::OutlookNotConfigured.into();
                    c.connection_retryable = false;
                    c.sync_to_ui(w);
                });
                return;
            }
        }
        RefreshProvider::Google => {
            if !lightcal::calendars::google::valid_client_id(&client_id)
                || !lightcal::calendars::google::valid_client_secret(&client_secret)
            {
                with_active_controller(weak, |c, w| {
                    c.add_account_open = false;
                    c.connection_message =
                        if lightcal::calendars::google::valid_client_id(&client_id) {
                            lightcal::i18n::CalendarFailure::GoogleSecretMissing
                        } else {
                            lightcal::i18n::CalendarFailure::GoogleNotConfigured
                        }
                        .into();
                    c.connection_retryable = false;
                    c.sync_to_ui(w);
                });
                return;
            }
        }
    }
    with_active_controller(weak, |c, _| {
        c.pending_legacy_add_choice = None;
    });
    run_calendar_action(
        weak.clone(),
        CalendarAction::AddAccount {
            provider,
            client_id,
            client_secret,
        },
        use_synthetic,
    );
}

fn start_provider_reconnect(
    weak: &slint::Weak<AppWindow>,
    ctrl: &Rc<RefCell<AppController>>,
    provider: RefreshProvider,
    key: String,
    use_synthetic: bool,
) {
    let (client_id, client_secret, storage_blocked) = {
        let c = ctrl.borrow();
        let existing = c
            .accounts
            .iter()
            .find(|a| a.provider == provider && a.key == key);
        let (cid, csec) = match provider {
            RefreshProvider::Microsoft => (
                existing
                    .and_then(|a| a.client_id.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| c.prefs.microsoft_client_id.clone()),
                String::new(),
            ),
            RefreshProvider::Google => (
                existing
                    .and_then(|a| a.client_id.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| c.prefs.google_client_id.clone()),
                existing
                    .and_then(|a| a.client_secret.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| c.prefs.google_client_secret.clone()),
            ),
        };
        (cid, csec, c.storage_issue.is_some())
    };
    if storage_blocked {
        return;
    }
    match provider {
        RefreshProvider::Microsoft => {
            if !lightcal::calendars::microsoft::valid_client_id(&client_id) {
                with_active_controller(weak, |c, w| {
                    c.connection_message =
                        lightcal::i18n::CalendarFailure::OutlookNotConfigured.into();
                    c.connection_retryable = false;
                    c.sync_to_ui(w);
                });
                return;
            }
        }
        RefreshProvider::Google => {
            if !lightcal::calendars::google::valid_client_id(&client_id)
                || !lightcal::calendars::google::valid_client_secret(&client_secret)
            {
                with_active_controller(weak, |c, w| {
                    c.connection_message =
                        if lightcal::calendars::google::valid_client_id(&client_id) {
                            lightcal::i18n::CalendarFailure::GoogleSecretMissing
                        } else {
                            lightcal::i18n::CalendarFailure::GoogleNotConfigured
                        }
                        .into();
                    c.connection_retryable = false;
                    c.sync_to_ui(w);
                });
                return;
            }
        }
    }
    run_calendar_action(
        weak.clone(),
        CalendarAction::ReconnectAccount {
            provider,
            key,
            client_id,
            client_secret,
        },
        use_synthetic,
    );
}

/// Account card menu: Show all / Hide all, and Disconnect / Turn off.
fn wire_account_card_sources(ui: &AppWindow, use_synthetic: bool) {
    {
        let weak = ui.as_weak();
        ui.on_bulk_toggle_account_sources(move |card_id, select_all| {
            with_active_controller(&weak, |c, w| {
                let ids: Vec<String> = if card_id == "windows" {
                    c.provider
                        .sources
                        .iter()
                        .filter(|s| {
                            s.id != lightcal::local_events::SOURCE_ID
                                && !s.id.starts_with("google:")
                                && !s.id.starts_with("graph:")
                                && !s.id.starts_with("ics:")
                        })
                        .map(|s| s.id.clone())
                        .collect()
                } else if let Some((provider, key)) = parse_account_card_id(card_id.as_str()) {
                    let prefix = provider.calendar_key_prefix(key);
                    c.provider
                        .sources
                        .iter()
                        .filter(|s| s.id.starts_with(&prefix))
                        .map(|s| s.id.clone())
                        .collect()
                } else {
                    Vec::new()
                };
                c.set_calendars_shown(ids, select_all);
                c.sync_to_ui(w);
            });
            // Providers download events for selected calendars only.
            request_visible_calendars(weak.clone(), use_synthetic);
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_disconnect_account(move |card_id| {
            if card_id == "windows" {
                with_active_controller(&weak, |c, w| {
                    c.turn_off_native_calendars();
                    c.sync_to_ui(w);
                });
                request_visible_calendars(weak.clone(), use_synthetic);
                return;
            }
            if let Some((provider, key)) = parse_account_card_id(card_id.as_str()) {
                run_calendar_action(
                    weak.clone(),
                    CalendarAction::DisconnectAccount {
                        provider,
                        key: key.to_string(),
                    },
                    use_synthetic,
                );
                return;
            }
            if card_id.starts_with("ics:") {
                run_calendar_action(
                    weak.clone(),
                    CalendarAction::RemoveIcs(card_id.to_string()),
                    use_synthetic,
                );
            }
        });
    }
}

fn wire_outlook_sign_in(ui: &AppWindow, ctrl: &Rc<RefCell<AppController>>, use_synthetic: bool) {
    let ctrl = Rc::clone(ctrl);
    let weak = ui.as_weak();
    ui.on_connect_microsoft(move || {
        start_provider_add(
            &weak,
            &ctrl,
            RefreshProvider::Microsoft,
            use_synthetic,
            false,
        );
    });
}

fn wire_google_sign_in(ui: &AppWindow, ctrl: &Rc<RefCell<AppController>>, use_synthetic: bool) {
    let ctrl = Rc::clone(ctrl);
    let weak = ui.as_weak();
    ui.on_choose_google_account(move || {
        start_provider_add(&weak, &ctrl, RefreshProvider::Google, use_synthetic, false);
    });
}

/// Fills the week-start menu with the seven day names, Monday first. The list is
/// updated in place, so a sync while the menu is open keeps its entries (and the
/// hovered one); only a language change rewrites the labels.
fn sync_first_weekday_entries(ui: &AppWindow, locale: LocaleCode) {
    use slint::Model;
    let entry = |day: Weekday| MenuEntry {
        code: SharedString::new(),
        label: lightcal::i18n::weekday_full(locale, day).into(),
        font: SharedString::new(),
    };
    let entries = ui.get_first_weekday_entries();
    if entries.row_count() != Weekday::ALL.len() {
        let fresh: Vec<MenuEntry> = Weekday::ALL.iter().map(|&day| entry(day)).collect();
        ui.set_first_weekday_entries(ModelRc::new(VecModel::from(fresh)));
        return;
    }
    for (row, &day) in Weekday::ALL.iter().enumerate() {
        let wanted = entry(day);
        if entries.row_data(row).as_ref() != Some(&wanted) {
            entries.set_row_data(row, wanted);
        }
    }
}

/// The Settings tab buttons, the gear and Close. `resize` fits the native window to the
/// view (true for Settings); tests pass a no-op so they never touch a real window.
fn wire_settings_navigation(
    ui: &AppWindow,
    ctrl: &Rc<RefCell<AppController>>,
    resize: fn(&AppWindow, bool),
) {
    let open_ctrl = Rc::clone(ctrl);
    let ui_weak = ui.as_weak();
    ui.on_open_settings(move |tab| {
        let mut c = open_ctrl.borrow_mut();
        if let Some(w) = ui_weak.upgrade() {
            let switching_view = !c.settings_open;
            #[cfg(target_os = "macos")]
            if switching_view {
                lightcal::platform::macos::begin_transition(
                    w.window(),
                    w.global::<Motion>().get_move(),
                );
            }
            c.open_settings_tab(tab);
            c.sync_to_ui(&w);
            if switching_view {
                resize(&w, true);
            }
            #[cfg(target_os = "macos")]
            if switching_view {
                lightcal::platform::macos::finish_transition();
            }
        }
    });
    let ctrl = Rc::clone(ctrl);
    let ui_weak = ui.as_weak();
    let close = Rc::new(move |animate: bool| {
        let mut c = ctrl.borrow_mut();
        if let Some(w) = ui_weak.upgrade() {
            #[cfg(target_os = "macos")]
            if animate {
                lightcal::platform::macos::begin_transition(
                    w.window(),
                    w.global::<Motion>().get_move(),
                );
            } else {
                lightcal::platform::macos::cancel_transition(w.window());
            }
            #[cfg(not(target_os = "macos"))]
            let _ = animate;
            c.close_settings();
            c.sync_to_ui(&w);
            resize(&w, false);
            w.invoke_focus_calendar_keys();
            #[cfg(target_os = "macos")]
            lightcal::platform::macos::finish_transition();
        }
    });
    let click_close = Rc::clone(&close);
    ui.on_close_settings(move || click_close(true));
    ui.on_close_settings_from_keyboard(move || close(false));
}

/// The "Week starts on" select: its menu offers all seven days.
fn wire_first_weekday(ui: &AppWindow, ctrl: &Rc<RefCell<AppController>>) {
    let ctrl = Rc::clone(ctrl);
    let ui_weak = ui.as_weak();
    ui.on_select_first_weekday_option(move |idx| {
        // A Monday-based index into the seven day names. Anything else is a UI bug: keep the
        // current day rather than save a different one. Release builds have no console, so
        // the message shows only when running a debug build from a terminal.
        let Some(index) = u8::try_from(idx).ok().filter(|&i| i < 7) else {
            eprintln!("Lightcal: ignored week start index {idx}; expected 0 to 6");
            return;
        };
        let mut c = ctrl.borrow_mut();
        let day = Weekday::from_monday_index(index);
        c.prefs.first_weekday = day;
        c.cal_state.first_weekday = day;
        c.persist();
        if let Some(w) = ui_weak.upgrade() {
            c.sync_to_ui(&w);
        }
    });
}

/// Settings › Calendar › Time format. An editor left open behind Settings keeps its times,
/// rewritten in the new format.
fn wire_time_format(ui: &AppWindow, ctrl: &Rc<RefCell<AppController>>) {
    let ctrl = Rc::clone(ctrl);
    let ui_weak = ui.as_weak();
    ui.on_select_time_format(move |twelve_hour| {
        let format = if twelve_hour {
            TimeFormat::H12
        } else {
            TimeFormat::H24
        };
        let mut c = ctrl.borrow_mut();
        let previous = std::mem::replace(&mut c.prefs.time_format, format);
        if previous == format {
            return;
        }
        c.persist();
        if let Some(w) = ui_weak.upgrade() {
            if c.editor.is_some() {
                let locale = c.prefs.locale();
                let mut fields = local_editor::EditorFields::read(&w);
                fields.change_format(locale, locale, previous, format);
                fields.write(&w);
                if let Some(editor) = c.editor.as_mut() {
                    editor.refresh_time_error(&fields, locale, format);
                }
            }
            c.sync_to_ui(&w);
        }
    });
}

/// The language select: its two-column menu lists every language.
fn wire_language(ui: &AppWindow, ctrl: &Rc<RefCell<AppController>>) {
    let ctrl = Rc::clone(ctrl);
    let ui_weak = ui.as_weak();
    ui.on_select_language(move |code| {
        let mut c = ctrl.borrow_mut();
        let loc = LocaleCode::from_code_or_default(code.as_str());
        let previous = c.prefs.locale();
        c.prefs.set_locale(loc);
        // The local calendar's name is translated.
        c.refresh_local_view();
        c.persist();
        if let Some(w) = ui_weak.upgrade() {
            if previous != loc && c.editor.is_some() && c.prefs.time_format == TimeFormat::H12 {
                let mut fields = local_editor::EditorFields::read(&w);
                fields.change_format(previous, loc, TimeFormat::H12, TimeFormat::H12);
                fields.write(&w);
                if let Some(editor) = c.editor.as_mut() {
                    editor.refresh_time_error(&fields, loc, TimeFormat::H12);
                }
            }
            c.sync_to_ui(&w);
        }
    });
}

/// Logical calendar height for the current date size, from the Slint Theme metrics.
fn calendar_height(ui: &AppWindow) -> f32 {
    ui.global::<Theme>()
        .invoke_calendar_height(ui.get_date_size())
}

fn sync_window_geometry(ui: &AppWindow, settings_open: bool) {
    let (logical_w, logical_h) = target_logical_size(settings_open, calendar_height(ui));

    #[cfg(windows)]
    {
        let hwnd = lightcal::platform::windows::find_lightcal_hwnd();
        if !hwnd.is_null() {
            // One SetWindowPos sizes and moves the window together. Resizing through Slint
            // first showed the new size in the old place for about 20 ms, then a jump.
            let placed = unsafe {
                lightcal::platform::windows::position_window_by_tray(hwnd, logical_w, logical_h)
            };
            if !placed {
                // Windows clamped it to limits Slint still held for the previous view: give
                // Slint the new size, then place the window again.
                ui.window().set_size(LogicalSize::new(logical_w, logical_h));
                let placed = unsafe {
                    lightcal::platform::windows::position_window_by_tray(hwnd, logical_w, logical_h)
                };
                if !placed {
                    // Slint applies new limits once it handles events: place it again then,
                    // for the view shown at that moment (it may have switched back).
                    let ui_weak = ui.as_weak();
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        let Some(ui) = ui_weak.upgrade() else {
                            return;
                        };
                        let (w, h) =
                            target_logical_size(ui.get_settings_open(), calendar_height(&ui));
                        let hwnd = lightcal::platform::windows::find_lightcal_hwnd();
                        // SAFETY: find_lightcal_hwnd returns this process's live window, or
                        // null, which the call ignores.
                        unsafe {
                            lightcal::platform::windows::position_window_by_tray(hwnd, w, h);
                        }
                        apply_window_chrome(&ui);
                    });
                }
            }
            apply_window_chrome(ui);
            return;
        }
    }

    ui.window().set_size(LogicalSize::new(logical_w, logical_h));

    #[cfg(target_os = "macos")]
    if ui.window().is_visible() {
        lightcal::platform::macos::place(ui.window());
    }
    #[cfg(not(target_os = "macos"))]
    {
        let scale = ui.window().scale_factor().max(1.0);
        // Frameless window geometry anchored next to the System Tray, on any taskbar edge.
        let phys_w = (logical_w * scale).round() as i32;
        let phys_h = (logical_h * scale).round() as i32;
        let margin_phys = (12.0 * scale).round() as i32;
        let (work_area, edge) = primary_tray_area();
        let (x, y) = work_area.anchor_by_tray(edge, phys_w, phys_h, margin_phys);
        ui.window().set_position(PhysicalPosition::new(x, y));
    }
}

fn format_compact_summary(locale: LocaleCode, date: LocalDate, count: usize) -> String {
    let count_str = format_event_count(locale, count);
    match locale {
        LocaleCode::En => {
            let wd = match date.weekday() {
                Weekday::Monday => "MON",
                Weekday::Tuesday => "TUE",
                Weekday::Wednesday => "WED",
                Weekday::Thursday => "THU",
                Weekday::Friday => "FRI",
                Weekday::Saturday => "SAT",
                Weekday::Sunday => "SUN",
            };
            let m_short = match date.month {
                1 => "JAN",
                2 => "FEB",
                3 => "MAR",
                4 => "APR",
                5 => "MAY",
                6 => "JUN",
                7 => "JUL",
                8 => "AUG",
                9 => "SEP",
                10 => "OCT",
                11 => "NOV",
                12 => "DEC",
                _ => "OCT",
            };
            let c_upper = count_str.to_uppercase();
            format!("{wd}, {m_short} {} · {c_upper}", date.day)
        }
        LocaleCode::Ru => {
            let wd = match date.weekday() {
                Weekday::Monday => "ПН",
                Weekday::Tuesday => "ВТ",
                Weekday::Wednesday => "СР",
                Weekday::Thursday => "ЧТ",
                Weekday::Friday => "ПТ",
                Weekday::Saturday => "СБ",
                Weekday::Sunday => "ВС",
            };
            let m_short = match date.month {
                1 => "ЯНВ",
                2 => "ФЕВ",
                3 => "МАР",
                4 => "АПР",
                5 => "МАЯ",
                6 => "ИЮН",
                7 => "ИЮЛ",
                8 => "АВГ",
                9 => "СЕН",
                10 => "ОКТ",
                11 => "НОЯ",
                12 => "ДЕК",
                _ => "ОКТ",
            };
            let c_upper = count_str.to_uppercase();
            format!("{wd}, {} {m_short} · {c_upper}", date.day)
        }
        LocaleCode::Es => {
            let wd = match date.weekday() {
                Weekday::Monday => "LUN",
                Weekday::Tuesday => "MAR",
                Weekday::Wednesday => "MIÉ",
                Weekday::Thursday => "JUE",
                Weekday::Friday => "VIE",
                Weekday::Saturday => "SÁB",
                Weekday::Sunday => "DOM",
            };
            let m_short = match date.month {
                1 => "ENE",
                2 => "FEB",
                3 => "MAR",
                4 => "ABR",
                5 => "MAY",
                6 => "JUN",
                7 => "JUL",
                8 => "AGO",
                9 => "SEP",
                10 => "OCT",
                11 => "NOV",
                12 => "DIC",
                _ => "OCT",
            };
            let c_upper = count_str.to_uppercase();
            format!("{wd}, {} {m_short} · {c_upper}", date.day)
        }
        LocaleCode::Ja => {
            let wd = weekday_short(locale, date.weekday());
            format!("{}月{}日 ({wd}) · {count_str}", date.month, date.day)
        }
        LocaleCode::De | LocaleCode::Fr | LocaleCode::PtBr | LocaleCode::Uk => format!(
            "{} · {}",
            lightcal::i18n::format_short_date(locale, date).to_uppercase(),
            count_str.to_uppercase()
        ),
        LocaleCode::ZhHans | LocaleCode::Ko => format!(
            "{} · {count_str}",
            lightcal::i18n::format_short_date(locale, date)
        ),
    }
}

impl AppController {
    /// Replaces the provider calendars and rebuilds what the calendar shows.
    pub(crate) fn set_remote_snapshot(&mut self, snapshot: ProviderSnapshot) {
        let status = snapshot.status.clone();
        self.remote = snapshot;
        self.rebuild_calendar_view(status);
    }

    /// Takes freshly loaded local events. A recovered or restored copy is written back at
    /// once, so the main file is repaired and the notice does not return on the next
    /// start.
    pub(crate) fn apply_local_events(&mut self, local: lightcal::local_events::LocalEvents) {
        self.local = local;
        if self.local.take_repair() {
            let (events, copy_first) = self.local.take_save();
            if let Some(writer) = &self.local_writer {
                let _ = writer.submit(events, copy_first);
            }
        }
        self.refresh_local_view();
    }

    /// After the 3 s lock timeout: shows local events as unavailable when the lock is
    /// still awaited, not when it is held and only the file read is slow. Returns whether
    /// anything changed.
    pub(crate) fn local_lock_timeout(&mut self, lock_taken: bool) -> bool {
        if !self.local.is_loading() || lock_taken {
            return false;
        }
        self.local.mark_lock_timeout();
        self.refresh_local_view();
        true
    }

    /// Rebuilds what the calendar shows after local events or the language changed,
    /// keeping the provider status on screen.
    pub(crate) fn refresh_local_view(&mut self) {
        let status = self.provider.status.clone();
        self.rebuild_calendar_view(status);
    }

    /// Provider sources and occurrences with the local calendar added. The status is the
    /// providers' only, so the local calendar never hides an empty or failed provider.
    fn rebuild_calendar_view(&mut self, status: lightcal::platform::ProviderStatus) {
        let mut sources = Vec::with_capacity(self.remote.sources.len() + 1);
        if !cfg!(all(target_os = "macos", not(test))) {
            sources.push(lightcal::local_events::source(self.prefs.locale()));
        }
        sources.extend(self.remote.sources.iter().cloned());
        let mut occurrences = self.remote.occurrences.clone();
        if !cfg!(all(target_os = "macos", not(test))) {
            occurrences.extend(self.local.occurrences());
        }
        self.provider = ProviderSnapshot {
            status,
            sources,
            occurrences,
        };
    }

    pub(crate) fn sync_to_ui(&self, ui: &AppWindow) {
        #[cfg(target_os = "macos")]
        {
            ui.set_macos(!cfg!(test));
            // Headless unit tests run concurrently on worker threads. They must
            // not update the process-global AppKit menu or its Objective-C objects.
            #[cfg(not(test))]
            lightcal::platform::macos::sync(&self.prefs, self.settings_open);
        }
        let locale = self.prefs.locale();
        let active_count = self
            .provider
            .sources
            .iter()
            .filter(|source| self.prefs.selected_calendar_ids.contains(&source.id))
            .count();
        let strings = catalog(locale);
        let dark_mode = resolve_dark_mode(self.prefs.theme);
        let managed = lightcal::installer::package_managed();
        ui.set_package_managed_updates(managed);

        apply_system_font(ui, locale);
        let theme_changed = ui.get_dark_mode() != dark_mode;
        ui.set_dark_mode(dark_mode);
        if theme_changed {
            apply_window_chrome(ui);
        }
        ui.global::<Motion>()
            .set_enabled((self.animation_effects)());
        ui.set_settings_open(self.settings_open);
        ui.set_settings_tab(self.settings_tab);
        if self.settings_open {
            // The grid is gone; it is rebuilt with no highlight when Settings closes.
            hover_follow::clear_hover(ui);
            month_fade::settle_month_fade(ui);
        }

        let now = chrono::Local::now();
        ui.set_live_day_text(self.cal_state.today.day.to_string().into());
        ui.set_live_weekday_date_text(
            format!(
                "{} {}",
                weekday_short(locale, self.cal_state.today.weekday()),
                self.cal_state.today.day
            )
            .into(),
        );
        ui.set_live_time_text(self.clock_text(&now).into());
        #[cfg(windows)]
        self.sync_icons(now);

        let grid = self.cal_state.build_grid(
            &self.provider.occurrences,
            &self.prefs.selected_calendar_ids,
        );

        ui.set_is_current_month(grid.is_current_month);
        ui.set_current_month_badge(strings.current_month_badge.into());
        ui.set_today_button_label(strings.today_button.into());
        ui.set_week_header_label(strings.week_col_header.into());
        ui.set_show_week_numbers(self.prefs.show_week_numbers);
        ui.set_show_weekday_header(true);

        let wd_headers: Vec<SharedString> = grid
            .weekdays
            .iter()
            .map(|&d| SharedString::from(weekday_short(locale, d)))
            .collect();
        ui.set_weekday_headers(ModelRc::new(VecModel::from(wd_headers)));

        let iso_wks: Vec<SharedString> = grid
            .iso_weeks
            .iter()
            .map(|w| SharedString::from(w.to_string()))
            .collect();
        ui.set_iso_weeks(ModelRc::new(VecModel::from(iso_wks)));

        let mut selected_total_events = 0usize;
        let cell_items: Vec<DayCellData> = grid
            .cells
            .iter()
            .map(|c| {
                if c.is_selected {
                    selected_total_events = c.total_event_count;
                }
                let dot = |i: usize| {
                    c.dot_colors
                        .get(i)
                        .map(|hex| mark_color(hex))
                        .unwrap_or_default()
                };
                let (d1, d2, d3) = (dot(0), dot(1), dot(2));
                let date_desc = format_date_line(locale, c.date, true);
                let ev_desc = format_event_count(locale, c.total_event_count);
                DayCellData {
                    day_number: c.date.day.to_string().into(),
                    in_month: c.in_displayed_month,
                    is_today: c.is_today,
                    is_selected: c.is_selected,
                    is_gray_weekday: c.is_gray_weekday,
                    dot_count: c.dot_colors.len() as i32,
                    dot1: d1,
                    dot2: d2,
                    dot3: d3,
                    accessible_label: format!("{date_desc}, {ev_desc}").into(),
                }
            })
            .collect();
        ui.set_month_view(MonthViewData {
            title: format_month_year(locale, grid.displayed_month).into(),
            cells: ModelRc::new(VecModel::from(cell_items)),
        });

        ui.set_selected_date_line(
            format_date_line(
                locale,
                self.cal_state.selected_date,
                self.prefs.show_weekday,
            )
            .into(),
        );
        ui.set_selected_event_summary(format_event_count(locale, selected_total_events).into());
        ui.set_active_calendars_label(format_calendar_count(locale, active_count).into());
        ui.set_back_to_calendar_text(strings.back_to_calendar.into());
        self.sync_calendar_view(ui, &grid);
        self.sync_local_editor(ui);

        let compact_events = if selected_total_events > 0 {
            selected_total_events.min(2)
        } else {
            0
        };
        let compact_summary =
            format_compact_summary(locale, self.cal_state.selected_date, compact_events);
        ui.set_compact_summary_header(compact_summary.into());

        ui.set_sync_status_text(format_sync_status(locale, active_count).into());

        // Settings properties
        ui.set_settings_title_text(strings.settings_title.into());
        ui.set_preferences_subtitle_text(strings.preferences_subtitle.into());
        ui.set_section_region_text(strings.section_region.into());
        ui.set_section_startup_text(strings.section_startup.into());
        ui.set_desc_auto_install_text(strings.desc_auto_install.into());
        ui.set_nav_general_text(strings.nav_general.into());
        ui.set_nav_appearance_text(strings.nav_appearance.into());
        ui.set_nav_calendars_text(strings.nav_calendars.into());
        ui.set_nav_about_text(strings.nav_about.into());
        ui.set_general_subtitle_text(strings.general_subtitle.into());
        ui.set_appearance_subtitle_text(strings.appearance_subtitle.into());
        ui.set_calendars_subtitle_text(strings.calendars_subtitle.into());
        ui.set_label_language_text(strings.label_language.into());
        ui.set_desc_language_text(strings.desc_language.into());
        ui.set_label_first_weekday_text(strings.label_first_weekday.into());
        ui.set_label_time_format_text(strings.label_time_format.into());
        // The choices are the same time on each clock, so they need no translation.
        const SAMPLE: u16 = 14 * 60 + 30;
        ui.set_time_format_24_label(format_clock(locale, TimeFormat::H24, SAMPLE).into());
        ui.set_time_format_12_label(format_clock(locale, TimeFormat::H12, SAMPLE).into());
        ui.set_twelve_hour(self.prefs.time_format == TimeFormat::H12);
        ui.set_label_show_week_numbers_text(strings.label_show_week_numbers.into());
        ui.set_desc_show_week_numbers_text(strings.desc_show_week_numbers.into());
        let startup = lightcal::i18n::startup_copy(locale);
        let mac_labels = lightcal::i18n::mac_labels(locale);
        let mac_menu = lightcal::i18n::mac_menu_labels(locale);
        ui.set_mac_weekday_label(mac_labels[0].into());
        ui.set_mac_weekday_off_label(mac_labels[1].into());
        ui.set_mac_weekday_short_label(mac_labels[2].into());
        ui.set_mac_weekday_full_label(mac_labels[3].into());
        ui.set_mac_month_label(mac_labels[4].into());
        ui.set_mac_open_calendar_label(mac_menu[1].into());
        ui.set_mac_calendars_desc(lightcal::i18n::mac_calendars_desc(locale).into());
        ui.set_mac_weekday(match self.prefs.mac_weekday {
            lightcal::preferences::MenuWeekday::Off => 0,
            lightcal::preferences::MenuWeekday::Short => 1,
            lightcal::preferences::MenuWeekday::Full => 2,
        });
        ui.set_mac_month(self.prefs.mac_show_month);
        ui.set_label_startup_text(if cfg!(target_os = "macos") {
            mac_labels[7].into()
        } else {
            startup.label.into()
        });
        ui.set_desc_startup_text(startup.description.into());
        ui.set_label_shortcut_text(strings.label_shortcut.into());
        ui.set_desc_shortcut_text(strings.desc_shortcut.into());
        ui.set_label_theme_text(strings.label_theme.into());
        ui.set_desc_theme_text(strings.desc_theme.into());
        ui.set_label_gray_weekdays_text(strings.label_gray_weekdays.into());
        ui.set_desc_gray_weekdays_text(strings.desc_gray_weekdays.into());
        ui.set_label_highlight_current_month_text(strings.label_highlight_current_month.into());
        ui.set_desc_highlight_current_month_text(strings.desc_highlight_current_month.into());
        ui.set_label_show_event_dots_text(strings.label_show_event_dots.into());
        ui.set_desc_show_event_dots_text(strings.desc_show_event_dots.into());
        ui.set_label_decoration_text(strings.label_decoration.into());
        ui.set_decoration_none_label(strings.decoration_none.into());
        ui.set_decoration_koi_label(strings.decoration_koi.into());
        ui.set_decoration_garland_label(strings.decoration_garland.into());
        ui.set_label_date_size_text(strings.label_date_size.into());
        ui.set_date_size_standard_label(strings.date_size_standard.into());
        ui.set_date_size_large_label(strings.date_size_large.into());
        ui.set_date_size_larger_label(strings.date_size_larger.into());
        let icon_label = lightcal::i18n::icon_label(locale, ui.get_macos());
        ui.set_label_tray_mode_text(icon_label.into());
        ui.set_desc_tray_mode_text(strings.desc_tray_mode.into());
        ui.set_label_tray_palette_text(icon_label.into());
        ui.set_desc_tray_palette_text(strings.desc_tray_palette.into());
        ui.set_palette_colored_text(strings.palette_colored.into());
        ui.set_palette_monochrome_text(strings.palette_monochrome.into());
        ui.set_provider_heading_text(strings.provider_heading.into());
        let labels = lightcal::i18n::connection_labels(locale);
        ui.set_connect_microsoft_label(labels[1].into());
        ui.set_disconnect_microsoft_label(labels[2].into());
        ui.set_ics_name_placeholder(labels[3].into());
        ui.set_ics_url_placeholder(labels[4].into());
        ui.set_add_ics_label(labels[5].into());
        ui.set_remove_source_label(labels[6].into());
        ui.set_legacy_windows_label(labels[7].into());
        ui.set_install_update_label(labels[8].into());
        ui.set_auto_install_label(labels[9].into());
        ui.set_legacy_windows_enabled(self.prefs.windows_calendars_enabled);
        ui.set_auto_install_updates(self.prefs.auto_install_updates);
        ui.set_install_busy(self.install_busy);
        ui.set_install_status_text(self.install_status.clone().into());
        ui.set_connection_busy(self.connection_busy);
        ui.set_connection_message(self.connection_message.render(locale).into());
        ui.set_connection_retryable(
            self.connection_retryable && !self.connection_message.is_empty(),
        );
        ui.set_startup_warning(self.startup_warning.clone().into());
        ui.set_dismiss_label_text(catalog(self.prefs.locale()).dismiss_label.into());
        let storage_blocked = self.storage_issue.is_some();
        let account_idle = !self.connection_busy && !self.provider_loading && !storage_blocked;
        ui.set_provider_loading(self.provider_loading);
        let first_ms = self
            .accounts
            .iter()
            .find(|a| a.provider == RefreshProvider::Microsoft);
        let ms_state = first_ms.map_or(
            lightcal::calendars::account::AccountState::Disconnected,
            |a| a.state.clone(),
        );
        ui.set_account_status_text(ms_state.status_text(locale).into());
        ui.set_account_connected(matches!(
            ms_state,
            lightcal::calendars::account::AccountState::Connected { .. }
        ));
        ui.set_account_needs_signin(matches!(
            ms_state,
            lightcal::calendars::account::AccountState::NeedsSignIn
        ));
        ui.set_sign_in_cancelled(self.sign_in_cancelled);
        ui.set_add_account_open(self.add_account_open);
        ui.set_ics_dialog_open(self.ics_dialog_open);
        let (
            change,
            conflict_line,
            add_title,
            add_intro,
            google,
            google_desc,
            outlook_desc,
            ics_label,
            ics_desc,
            waiting,
            cancel,
            try_again,
            cancelled,
            stale,
            reconnect,
            no_cals,
            ics_title,
            privacy,
            stays,
            subscribe,
            _,
        ) = match locale {
            LocaleCode::Ru => (
                "Изменить",
                "Занято другим приложением",
                "Добавить аккаунт",
                "Выберите источник только для чтения.",
                "Google Календарь",
                "Войти через аккаунт Google.",
                "Рабочий, учебный или личный аккаунт.",
                "Закрытая ссылка ICS",
                "Подписка по адресу календаря.",
                "Ожидание браузера…",
                "Отмена",
                "Ещё раз",
                "Вход отменён. Аккаунты не изменились.",
                "События могут быть устаревшими.",
                "Переподключить",
                "У этого аккаунта нет календарей.",
                "Добавить ссылку на календарь",
                "Кто знает адрес, тот читает календарь.",
                "Остаётся на этом компьютере.",
                "Подписаться",
                "Вход в Google недоступен в этой версии Lightcal.",
            ),
            LocaleCode::Es => (
                "Cambiar",
                "Lo usa otra aplicación",
                "Añadir una cuenta",
                "Elige una fuente de solo lectura.",
                "Google Calendar",
                "Conecta tu cuenta de Google.",
                "Cuenta personal, del trabajo o de la escuela.",
                "Enlace ICS privado",
                "Suscríbete con una dirección de calendario.",
                "Esperando al navegador…",
                "Cancelar",
                "Reintentar",
                "Inicio de sesión cancelado. Las cuentas no cambiaron.",
                "Los eventos pueden estar desactualizados.",
                "Reconectar",
                "No hay calendarios en esta cuenta.",
                "Añadir un enlace de calendario",
                "Quien tenga la dirección puede leer el calendario.",
                "Se queda en este equipo.",
                "Suscribirse",
                "El inicio de sesión en Google no está disponible en esta versión de Lightcal.",
            ),
            LocaleCode::Ja => (
                "変更",
                "他のアプリが使用中",
                "アカウントを追加",
                "読み取り専用のソースを選びます。",
                "Google カレンダー",
                "Google アカウントで接続します。",
                "職場、学校、または個人のアカウント。",
                "非公開 ICS リンク",
                "カレンダーのアドレスで購読します。",
                "ブラウザーを待っています…",
                "キャンセル",
                "再試行",
                "サインインを取り消しました。アカウントは変更されていません。",
                "予定が最新ではない可能性があります。",
                "再接続",
                "このアカウントにカレンダーはありません。",
                "カレンダーのリンクを追加",
                "アドレスを知っている人はカレンダーを読めます。",
                "このコンピューターに残ります。",
                "購読",
                "この Lightcal では Google にサインインできません。",
            ),
            LocaleCode::En => (
                "Change",
                "Used by another app",
                "Add an account",
                "Choose a read-only source.",
                "Google Calendar",
                "Connect using your Google account.",
                "Work, school, or a personal account.",
                "Private ICS link",
                "Subscribe using a calendar address.",
                "Waiting for browser…",
                "Cancel",
                "Try again",
                "Sign-in cancelled. Your accounts are unchanged.",
                "Events may be out of date.",
                "Reconnect",
                "No calendars found for this account.",
                "Add a calendar link",
                "Anyone with the address can read this calendar.",
                "Stays on this computer.",
                "Subscribe",
                "Google sign-in isn’t available in this copy of Lightcal.",
            ),
            LocaleCode::De => (
                "Ändern",
                "Von einer anderen App belegt",
                "Konto hinzufügen",
                "Wählen Sie eine schreibgeschützte Quelle.",
                "Google Kalender",
                "Mit Ihrem Google-Konto verbinden.",
                "Geschäftlich, Schule oder privat.",
                "Privater ICS-Link",
                "Über eine Kalenderadresse abonnieren.",
                "Warten auf den Browser…",
                "Abbrechen",
                "Wiederholen",
                "Anmeldung abgebrochen. Ihre Konten sind unverändert.",
                "Termine sind möglicherweise veraltet.",
                "Neu verbinden",
                "Für dieses Konto wurden keine Kalender gefunden.",
                "Kalenderlink hinzufügen",
                "Wer die Adresse kennt, kann diesen Kalender lesen.",
                "Bleibt auf diesem Computer.",
                "Abonnieren",
                "Die Google-Anmeldung ist in dieser Version von Lightcal nicht verfügbar.",
            ),
            LocaleCode::Fr => (
                "Modifier",
                "Utilisé par une autre application",
                "Ajouter un compte",
                "Choisissez une source en lecture seule.",
                "Google Agenda",
                "Connectez-vous avec votre compte Google.",
                "Compte professionnel, scolaire ou personnel.",
                "Lien ICS privé",
                "Abonnez-vous avec l’adresse d’un agenda.",
                "En attente du navigateur…",
                "Annuler",
                "Réessayer",
                "Connexion annulée. Vos comptes n’ont pas changé.",
                "Les événements ne sont peut-être pas à jour.",
                "Reconnecter",
                "Aucun calendrier trouvé pour ce compte.",
                "Ajouter un lien de calendrier",
                "Toute personne qui a l’adresse peut lire ce calendrier.",
                "Reste sur cet ordinateur.",
                "S’abonner",
                "La connexion à Google n’est pas disponible dans cette version de Lightcal.",
            ),
            LocaleCode::PtBr => (
                "Alterar",
                "Usado por outro app",
                "Adicionar uma conta",
                "Escolha uma fonte somente leitura.",
                "Google Agenda",
                "Conecte usando sua conta do Google.",
                "Conta corporativa, de estudante ou pessoal.",
                "Link ICS privado",
                "Assine usando o endereço de um calendário.",
                "Aguardando o navegador…",
                "Cancelar",
                "Tentar novamente",
                "Login cancelado. Suas contas não foram alteradas.",
                "Os eventos podem estar desatualizados.",
                "Reconectar",
                "Nenhum calendário encontrado nesta conta.",
                "Adicionar um link de calendário",
                "Quem tiver o endereço pode ler este calendário.",
                "Fica neste computador.",
                "Assinar",
                "O login no Google não está disponível nesta versão do Lightcal.",
            ),
            LocaleCode::Uk => (
                "Змінити",
                "Використовує інший застосунок",
                "Додати обліковий запис",
                "Виберіть джерело лише для читання.",
                "Google Календар",
                "Під’єднайтеся через обліковий запис Google.",
                "Робочий, навчальний або особистий обліковий запис.",
                "Приватне посилання ICS",
                "Підписка за адресою календаря.",
                "Очікування браузера…",
                "Скасувати",
                "Ще раз",
                "Вхід скасовано. Облікові записи не змінилися.",
                "Події можуть бути застарілими.",
                "Під’єднати знову",
                "У цьому обліковому записі немає календарів.",
                "Додати посилання на календар",
                "Будь-хто з цією адресою може читати календар.",
                "Залишається на цьому комп’ютері.",
                "Підписатися",
                "Вхід у Google недоступний у цій версії Lightcal.",
            ),
            LocaleCode::ZhHans => (
                "更改",
                "已被其他应用占用",
                "添加帐户",
                "选择一个只读来源。",
                "Google 日历",
                "使用你的 Google 帐户连接。",
                "工作、学校或个人帐户。",
                "私有 ICS 链接",
                "使用日历地址订阅。",
                "正在等待浏览器…",
                "取消",
                "重试",
                "已取消登录。你的帐户没有变化。",
                "事件可能不是最新的。",
                "重新连接",
                "此帐户中没有日历。",
                "添加日历链接",
                "知道此地址的任何人都能读取此日历。",
                "仅保存在这台电脑上。",
                "订阅",
                "此版本的 Lightcal 无法登录 Google。",
            ),
            LocaleCode::Ko => (
                "변경",
                "다른 앱에서 사용 중",
                "계정 추가",
                "읽기 전용 소스를 선택하세요.",
                "Google 캘린더",
                "Google 계정으로 연결합니다.",
                "회사, 학교 또는 개인 계정.",
                "비공개 ICS 링크",
                "캘린더 주소로 구독합니다.",
                "브라우저를 기다리는 중…",
                "취소",
                "다시 시도",
                "로그인이 취소되었습니다. 계정은 변경되지 않았습니다.",
                "일정이 최신이 아닐 수 있습니다.",
                "다시 연결",
                "이 계정에는 캘린더가 없습니다.",
                "캘린더 링크 추가",
                "주소를 아는 사람은 누구나 이 캘린더를 읽을 수 있습니다.",
                "이 컴퓨터에만 저장됩니다.",
                "구독",
                "이 Lightcal 버전에서는 Google에 로그인할 수 없습니다.",
            ),
        };
        ui.set_shortcut_change_label(change.into());
        ui.set_shortcut_conflict_line(conflict_line.into());
        ui.set_add_account_title(add_title.into());
        ui.set_add_account_intro(add_intro.into());
        ui.set_google_account_label(google.into());
        ui.set_google_account_desc(google_desc.into());
        ui.set_outlook_account_desc(outlook_desc.into());
        ui.set_ics_account_label(ics_label.into());
        ui.set_ics_account_desc(ics_desc.into());
        ui.set_waiting_browser_text(waiting.into());
        ui.set_cancel_sign_in_label(cancel.into());
        ui.set_try_again_label(try_again.into());
        ui.set_sign_in_cancelled_text(cancelled.into());
        ui.set_events_stale_text(stale.into());
        ui.set_reconnect_label(reconnect.into());
        ui.set_no_calendars_text(no_cals.into());
        ui.set_ics_dialog_title(ics_title.into());
        ui.set_ics_privacy_text(privacy.into());
        ui.set_ics_stays_local_text(stays.into());
        ui.set_subscribe_label(subscribe.into());
        ui.set_ics_loading_text(
            match locale {
                LocaleCode::Ru => "Проверка календаря…",
                LocaleCode::Es => "Comprobando el calendario…",
                LocaleCode::Ja => "カレンダーを確認中…",
                LocaleCode::En => "Checking calendar…",
                LocaleCode::De => "Kalender wird geprüft…",
                LocaleCode::Fr => "Vérification du calendrier…",
                LocaleCode::PtBr => "Verificando o calendário…",
                LocaleCode::Uk => "Перевірка календаря…",
                LocaleCode::ZhHans => "正在检查日历…",
                LocaleCode::Ko => "캘린더 확인 중…",
            }
            .into(),
        );
        ui.set_google_unavailable_text(
            lightcal::i18n::calendar_failure_text(
                locale,
                lightcal::i18n::CalendarFailure::GoogleNotConfigured,
            )
            .into(),
        );
        ui.set_disconnect_google_label(
            match locale {
                LocaleCode::Ru => "Отключить Google",
                LocaleCode::Es => "Desconectar Google",
                LocaleCode::Ja => "Google を切断",
                LocaleCode::En => "Disconnect Google",
                LocaleCode::De => "Google trennen",
                LocaleCode::Fr => "Déconnecter Google",
                LocaleCode::PtBr => "Desconectar o Google",
                LocaleCode::Uk => "Від’єднати Google",
                LocaleCode::ZhHans => "断开 Google",
                LocaleCode::Ko => "Google 연결 끊기",
            }
            .into(),
        );
        // In the order the feeds are listed, like their cards; the map is keyed by random ids.
        ui.set_ics_status_text(
            self.provider
                .sources
                .iter()
                .filter_map(|source| self.ics_feed_errors.get(&source.id))
                .map(|error| lightcal::i18n::CalendarError::from(error.as_str()).render(locale))
                .collect::<Vec<_>>()
                .join("\n")
                .into(),
        );
        let first_google = self
            .accounts
            .iter()
            .find(|a| a.provider == RefreshProvider::Google);
        let google_connected = first_google.is_some_and(|a| {
            matches!(
                a.state,
                lightcal::calendars::account::AccountState::Connected { .. }
            )
        });
        let google_needs_signin = first_google.is_some_and(|a| {
            matches!(
                a.state,
                lightcal::calendars::account::AccountState::NeedsSignIn
            )
        });
        let google_label = first_google.and_then(|a| a.label.as_deref()).unwrap_or("");
        let google_error = first_google.map(|a| a.error.as_str()).unwrap_or("");
        ui.set_google_connected(google_connected);
        ui.set_google_needs_signin(google_needs_signin);
        ui.set_google_status_text(
            google_status_line(
                locale,
                google_connected,
                google_needs_signin,
                google_label,
                &lightcal::i18n::CalendarError::from(google_error).render(locale),
            )
            .into(),
        );
        ui.set_sign_in_title(
            if self.active_sign_in.provider() == Some(RefreshProvider::Google) {
                ui.get_google_account_label()
            } else {
                strings.outlook_section.into()
            },
        );
        ui.set_add_account_enabled(account_idle);
        let refresh_ready = !self.connection_busy && !self.provider_loading;
        ui.set_can_connect_microsoft(
            account_idle
                && ms_state.can_connect()
                && lightcal::calendars::microsoft::valid_client_id(&self.prefs.microsoft_client_id),
        );
        ui.set_can_disconnect_microsoft(account_idle && ms_state.can_disconnect());
        let has_any_source = self
            .provider
            .sources
            .iter()
            .any(|source| source.id.starts_with("ics:"))
            || !self.accounts.is_empty()
            || self.prefs.windows_calendars_enabled;
        ui.set_can_refresh_calendars(refresh_ready && has_any_source);
        ui.set_can_refresh_accounts(refresh_ready && (has_any_source || storage_blocked));
        ui.set_outlook_section_text(strings.outlook_section.into());
        ui.set_ics_section_text(strings.ics_section.into());
        ui.set_ics_help_text(strings.ics_help.into());
        ui.set_calendars_dot_note_text(strings.calendars_dot_note.into());
        ui.set_provider_error_text(match &self.provider.status {
            lightcal::platform::ProviderStatus::ProviderUnavailable(message) => {
                lightcal::i18n::CalendarError::from(message.as_str())
                    .render(locale)
                    .into()
            }
            _ => "".into(),
        });
        ui.set_refresh_button_text(strings.refresh_button.into());
        ui.set_updates_heading_text(strings.updates_heading.into());
        ui.set_about_link_text(strings.tray_about.into());
        ui.set_updates_check_button_text(strings.updates_check_button.into());
        ui.set_updates_open_release_button_text(strings.updates_open_release_button.into());
        ui.set_current_language_index(
            LocaleCode::ALL
                .iter()
                .position(|&l| l == locale)
                .unwrap_or(0) as i32,
        );
        ui.set_current_theme_code(self.prefs.theme.as_str().into());
        ui.set_current_tray_icon_mode(self.prefs.tray_icon_mode.as_str().into());
        ui.set_tray_icon_monochrome(self.prefs.tray_icon_monochrome);
        ui.set_highlight_current_month(self.prefs.highlight_current_month);
        ui.set_show_event_dots(self.prefs.show_event_dots);
        let today = self.cal_state.today;
        let garland_available = is_winter_garland_season(today);
        let active_decoration = self.prefs.effective_decoration(today);
        ui.set_garland_available(garland_available);
        ui.set_decoration(active_decoration.into());
        ui.set_show_koi(active_decoration == PrefCalendarDecoration::Koi);
        ui.set_show_garland(active_decoration == PrefCalendarDecoration::Garland);
        wake_koi(ui);
        ui.set_date_size(self.prefs.date_size.into());
        ui.set_auto_check_updates(self.prefs.auto_check_updates);
        let (check_title, check_description) = match locale {
            LocaleCode::En => (
                "Check for updates automatically",
                "Check at startup and daily; installation is controlled separately",
            ),
            LocaleCode::Ru => (
                "Автоматически проверять обновления",
                "При запуске и раз в сутки; установка включается отдельно",
            ),
            LocaleCode::Es => (
                "Buscar actualizaciones automáticamente",
                "Al iniciar y cada día; la instalación se configura aparte",
            ),
            LocaleCode::Ja => (
                "更新を自動確認",
                "起動時と毎日確認します。インストールは別に設定します",
            ),
            LocaleCode::De => (
                "Automatisch nach Updates suchen",
                "Beim Start und täglich; die Installation wird separat gesteuert",
            ),
            LocaleCode::Fr => (
                "Rechercher les mises à jour automatiquement",
                "Au démarrage et chaque jour\u{a0}; l’installation se règle à part",
            ),
            LocaleCode::PtBr => (
                "Verificar atualizações automaticamente",
                "Ao iniciar e diariamente; a instalação é configurada à parte",
            ),
            LocaleCode::Uk => (
                "Автоматично перевіряти оновлення",
                "Під час запуску й щодня; інсталяція вмикається окремо",
            ),
            LocaleCode::ZhHans => ("自动检查更新", "启动时和每天检查；安装单独设置"),
            LocaleCode::Ko => (
                "자동으로 업데이트 확인",
                "시작할 때와 매일 확인합니다. 설치는 따로 설정합니다",
            ),
        };
        ui.set_label_auto_updates_text(check_title.into());
        ui.set_desc_auto_updates_text(check_description.into());
        ui.set_label_license_source_text(strings.label_license_source.into());
        ui.set_desc_license_source_text(strings.desc_license_source.into());
        ui.set_app_version_line_text(lightcal::version::VERSION.into());
        ui.set_about_version_text(
            lightcal::i18n::about_version_line(locale, lightcal::version::VERSION).into(),
        );
        ui.set_app_name_text(strings.app_name.into());
        ui.set_provider_readonly_tag_text(strings.provider_readonly_tag.into());
        ui.set_shortcut_unset_text(strings.shortcut_unset.into());
        ui.set_license_short_text(strings.license_short.into());
        ui.set_shortcut_conflict_title(strings.shortcut_conflict_title.into());
        ui.set_shortcut_conflict_hint(strings.shortcut_conflict_hint.into());
        ui.set_shortcut_reset_label(strings.shortcut_reset_button.into());
        ui.set_calendars_denied_title_text(strings.calendars_denied_title.into());
        ui.set_calendars_denied_desc_text(strings.access_denied_desc.into());
        ui.set_open_privacy_settings_label(strings.open_privacy_settings_button.into());
        ui.set_retry_sync_label(strings.retry_sync_button.into());
        ui.set_calendars_empty_title_text(strings.calendars_empty_title.into());
        ui.set_calendars_empty_desc_text(strings.calendars_unavailable_desc.into());
        ui.set_add_calendar_account_label(strings.add_calendar_account_button.into());
        ui.set_add_calendar_label(strings.add_calendar_button.into());
        ui.set_checking_updates_label(strings.checking_updates_label.into());
        if let UpdateCheckState::UpdateAvailable { latest_version, .. } = &self.update_state {
            ui.set_update_available_badge_text(format!("v{latest_version}").into());
            let title = match locale {
                LocaleCode::En => format!("Version {latest_version} is available"),
                LocaleCode::Ru => format!("Доступна версия {latest_version}"),
                LocaleCode::Es => format!("La versión {latest_version} está disponible"),
                LocaleCode::Ja => format!("バージョン {latest_version} が利用できます"),
                LocaleCode::De => format!("Version {latest_version} ist verfügbar"),
                LocaleCode::Fr => format!("La version {latest_version} est disponible"),
                LocaleCode::PtBr => format!("A versão {latest_version} está disponível"),
                LocaleCode::Uk => format!("Доступна версія {latest_version}"),
                LocaleCode::ZhHans => format!("版本 {latest_version} 已可用"),
                LocaleCode::Ko => format!("새 버전이 있습니다: {latest_version}"),
            };
            ui.set_update_ready_title_text(title.into());
        } else {
            ui.set_update_available_badge_text(strings.update_available_badge.into());
            ui.set_update_ready_title_text(strings.update_ready_title.into());
        }
        let update_available =
            matches!(self.update_state, UpdateCheckState::UpdateAvailable { .. });
        if lightcal::installer::automatic_install_configured() {
            ui.set_install_update_label(labels[8].into());
            ui.set_update_ready_notes_text(strings.update_ready_notes.into());
            ui.set_desc_auto_install_text(strings.desc_auto_install.into());
        } else {
            ui.set_desc_auto_install_text(strings.manual_install_status.into());
            if update_available {
                ui.set_install_update_label(strings.download_release_button.into());
                ui.set_update_ready_notes_text(strings.manual_update_notes.into());
            } else {
                ui.set_install_update_label(labels[8].into());
                ui.set_update_ready_notes_text(strings.update_ready_notes.into());
            }
        }
        ui.set_release_notes_button_text(strings.release_notes_button.into());

        let theme_disp = match self.prefs.theme {
            ThemePreference::Light => strings.theme_light_obsidian,
            ThemePreference::Dark => strings.theme_dark_obsidian,
            ThemePreference::System => strings.theme_system_obsidian,
        };
        ui.set_current_theme_display(theme_disp.into());

        ui.set_first_weekday(self.prefs.first_weekday.monday_index() as i32);
        sync_first_weekday_entries(ui, locale);

        ui.set_active_calendars_count_label(
            format_active_calendars_heading(locale, active_count).into(),
        );

        let has_conflict = !self.shortcut_error.is_empty();
        ui.set_shortcut_has_conflict(has_conflict);
        ui.set_shortcut_can_clear(self.prefs.global_shortcut.is_some() || has_conflict);
        ui.set_shortcut_clear_label(strings.shortcut_clear.into());
        if let Some(conflict) = &self.conflicting_shortcut {
            ui.set_global_shortcut_display(conflict.clone().into());
        } else {
            ui.set_global_shortcut_display(
                self.prefs
                    .global_shortcut
                    .clone()
                    .unwrap_or_else(|| strings.shortcut_unset.to_string())
                    .into(),
            );
        }
        ui.set_shortcut_error_message(self.shortcut_error.clone().into());
        ui.set_startup_status_text(
            if self.startup_error.is_empty() {
                String::new()
            } else {
                lightcal::i18n::startup_failure_text(locale, cfg!(target_os = "macos")).into()
            }
            .into(),
        );
        ui.set_shortcut_record_label(strings.shortcut_record.into());
        // The menu lists every language by its own name in any UI language, so it is
        // built once; replacing it would recreate the open menu's entries.
        if slint::Model::row_count(&ui.get_language_options()) == 0 {
            let languages: Vec<MenuEntry> = LocaleCode::ALL
                .iter()
                .map(|option| MenuEntry {
                    code: option.as_str().into(),
                    label: option.display_name().into(),
                    font: language_font(*option).unwrap_or_default().into(),
                })
                .collect();
            ui.set_language_options(ModelRc::new(VecModel::from(languages)));
        }
        ui.set_theme_light_label(strings.theme_light_obsidian.into());
        ui.set_theme_dark_label(strings.theme_dark_obsidian.into());
        ui.set_theme_system_label(strings.theme_system_obsidian.into());
        ui.set_github_button_text(strings.github_repo_button.into());
        ui.set_koona_button_text(strings.koona_app_button.into());

        ui.set_calendars_access_denied(self.calendars_access_denied);
        ui.set_calendars_is_empty(self.calendars_is_empty);

        let is_checking = matches!(self.update_state, UpdateCheckState::Checking);
        let is_avail = matches!(self.update_state, UpdateCheckState::UpdateAvailable { .. });
        ui.set_update_is_checking(is_checking);
        ui.set_update_is_available(is_avail);

        let gray_set = self.prefs.gray_weekdays();
        // One letter per day, in calendar column order; `index` stays Monday-based.
        let first = self.prefs.first_weekday.monday_index();
        let chips: Vec<WeekdayChipItem> = (0..7u8)
            .map(|offset| Weekday::from_monday_index((first + offset) % 7))
            .map(|day| WeekdayChipItem {
                index: day.monday_index() as i32,
                label: lightcal::i18n::weekday_letter(locale, day).into(),
                active: gray_set.contains(day),
            })
            .collect();
        ui.set_gray_weekday_chips(ModelRc::new(VecModel::from(chips)));

        ui.set_start_with_windows(self.prefs.start_with_windows);

        let mut upd_text = format_update_status(locale, &self.update_state);
        if self.update_state == UpdateCheckState::Idle {
            upd_text=match locale {
                LocaleCode::En=>"Check stable GitHub releases. Installation requires a configured signing certificate.",
                LocaleCode::Ru=>"Проверка стабильных релизов GitHub. Для установки нужен настроенный сертификат подписи.",
                LocaleCode::Es=>"Buscar versiones estables en GitHub. La instalación requiere un certificado configurado.",
                LocaleCode::Ja=>"GitHub の安定版を確認します。インストールには署名証明書の設定が必要です。",
                LocaleCode::De=>"Prüft stabile GitHub-Versionen. Die Installation erfordert ein eingerichtetes Signaturzertifikat.",
                LocaleCode::Fr=>"Recherche les versions stables sur GitHub. L’installation exige un certificat de signature configuré.",
                LocaleCode::PtBr=>"Verifica versões estáveis no GitHub. A instalação exige um certificado de assinatura configurado.",
                LocaleCode::Uk=>"Перевірка стабільних випусків на GitHub. Для інсталяції потрібен налаштований сертифікат підпису.",
                LocaleCode::ZhHans=>"检查 GitHub 上的稳定版。安装需要已配置的签名证书。",
                LocaleCode::Ko=>"GitHub의 안정 버전을 확인합니다. 설치하려면 서명 인증서를 구성해야 합니다.",
            }.into();
        }
        if managed {
            upd_text=match locale {
                LocaleCode::En=>"MSIX updates are managed by Microsoft Store or the package deployment channel.",
                LocaleCode::Ru=>"Обновления MSIX выполняет Microsoft Store или канал установки пакета.",
                LocaleCode::Es=>"Microsoft Store o el canal de distribución administra las actualizaciones MSIX.",
                LocaleCode::Ja=>"MSIX の更新は Microsoft Store またはパッケージ配布元が管理します。",
                LocaleCode::De=>"MSIX-Updates verwaltet der Microsoft Store oder der Verteilungskanal des Pakets.",
                LocaleCode::Fr=>"Les mises à jour MSIX sont gérées par le Microsoft Store ou le canal de déploiement du package.",
                LocaleCode::PtBr=>"As atualizações MSIX são gerenciadas pela Microsoft Store ou pelo canal de distribuição do pacote.",
                LocaleCode::Uk=>"Оновленнями MSIX керує Microsoft Store або канал розповсюдження пакета.",
                LocaleCode::ZhHans=>"MSIX 更新由 Microsoft Store 或包分发渠道管理。",
                LocaleCode::Ko=>"MSIX 업데이트는 Microsoft Store 또는 패키지 배포 채널에서 관리합니다.",
            }.into();
        }
        ui.set_update_status_text(upd_text.into());
        self.sync_settings_view(ui);

        #[cfg(windows)]
        if let Some(tray) = &self.tray_icon {
            let tip = format!(
                "Lightcal · {}",
                format_date_line(locale, self.cal_state.today, true)
            );
            let _ = tray.set_tooltip(Some(&tip));
        }
        #[cfg(windows)]
        self.tray_menu.relabel(locale);

        #[cfg(windows)]
        invalidate_taskbar_preview();
    }

    /// Redraws the tray icon and the window icon (Alt+Tab and an unpinned taskbar button)
    /// from the current date, time, preferences and shell theme and icon size. A UI sync
    /// calls it,
    /// and so does a DPI, display or system setting change (`ensure_window_hooks`).
    /// The tray icon is handed to Explorer only when its inputs changed, so a setting
    /// broadcast or a UI sync that changes nothing does not make it flicker.
    /// Inputs are recorded only once the tray took them, so a failed update (Explorer
    /// restarting, say) is retried on the next sync. `now` is the caller's clock reading,
    /// so the icons and the live time text agree.
    #[cfg(windows)]
    fn sync_icons(&self, now: chrono::DateTime<chrono::Local>) {
        let inputs = self.icon_inputs(now);
        let shown = sync_tray(
            SYNCED_ICONS.with(|synced| synced.get()),
            inputs,
            || match &self.tray_icon {
                Some(tray) => {
                    tray_icon_image(inputs).is_some_and(|icon| tray.set_icon(Some(icon)).is_ok())
                }
                None => true,
            },
        );
        SYNCED_ICONS.with(|synced| synced.set(shown));
        set_native_window_icon(inputs);
    }

    /// What the tray and window icons show at `now`. The shell theme is read once here,
    /// so both icons always use the same ink.
    #[cfg(windows)]
    fn icon_inputs(&self, now: chrono::DateTime<chrono::Local>) -> IconInputs {
        IconInputs::new(
            self.prefs.tray_icon_mode,
            self.prefs.tray_icon_monochrome,
            self.cal_state.today.day,
            self.cal_state.today.weekday(),
            (now.hour() as u8, now.minute() as u8),
            self.prefs.time_format,
            lightcal::platform::windows::icon::taskbar_prefers_dark_mode(resolve_dark_mode(
                self.prefs.theme,
            )),
        )
    }

    /// `at` as a clock time in the user's language and time format.
    fn clock_text(&self, at: &chrono::DateTime<chrono::Local>) -> String {
        format_clock(
            self.prefs.locale(),
            self.prefs.time_format,
            (at.hour() * 60 + at.minute()) as u16,
        )
    }

    /// Settings › Calendar › Date size. The window resizes when Settings closes.
    fn select_date_size(&mut self, size: DateSize) {
        if self.prefs.date_size == size {
            return;
        }
        self.prefs.date_size = size;
        self.persist();
    }

    /// Saves the preferences. Calendars only demo mode selected are left out, so the
    /// saved selection stays the user's.
    fn persist(&self) {
        if self.demo_shown.is_empty() {
            let _ = self.store.save(&self.prefs);
            return;
        }
        let mut prefs = self.prefs.clone();
        prefs
            .selected_calendar_ids
            .retain(|id| !self.demo_shown.contains(id));
        let _ = self.store.save(&prefs);
    }

    /// Shows or hides a calendar and saves the choice, which is the user's from then on,
    /// in demo mode too.
    pub(crate) fn toggle_calendar(&mut self, id: String) {
        self.demo_shown.remove(&id);
        if !self.prefs.selected_calendar_ids.remove(&id) {
            self.prefs.selected_calendar_ids.insert(id);
        }
        self.persist();
    }

    /// Shows or hides several calendars at once and saves the choice as the user's.
    fn set_calendars_shown(&mut self, ids: Vec<String>, shown: bool) {
        for id in ids {
            self.demo_shown.remove(&id);
            if shown {
                self.prefs.selected_calendar_ids.insert(id);
            } else {
                self.prefs.selected_calendar_ids.remove(&id);
            }
        }
        self.persist();
    }
}

/// Settings and About (ADR 0011): copy, account cards and update status.
impl AppController {
    pub(crate) fn total_account_cards(&self) -> usize {
        let ics_count = self
            .provider
            .sources
            .iter()
            .filter(|s| s.id != lightcal::local_events::SOURCE_ID && s.id.starts_with("ics:"))
            .count();
        let has_windows_sources = self.provider.sources.iter().any(|s| {
            s.id != lightcal::local_events::SOURCE_ID
                && !s.id.starts_with("google:")
                && !s.id.starts_with("graph:")
                && !s.id.starts_with("ics:")
        });
        self.accounts.len()
            + ics_count
            + usize::from(
                self.prefs.windows_calendars_enabled
                    || has_windows_sources
                    || self.calendars_access_denied,
            )
    }

    fn sync_settings_view(&self, ui: &AppWindow) {
        use lightcal::calendars::account::MicrosoftAccountState as Ms;
        use lightcal::i18n::{settings_text, updated_ago};
        let locale = self.prefs.locale();
        let st = settings_text(locale);
        let macos = ui.get_macos();
        let strings = catalog(locale);
        let now = chrono::Local::now();
        let updated = self
            .last_refreshed
            .map(|at| updated_ago(locale, (now - at).num_minutes(), &self.clock_text(&at)));
        let offline_text = match self.last_refreshed {
            Some(at) => lightcal::i18n::offline_saved_at(locale, &self.clock_text(&at)),
            None => st.offline_plain.to_string(),
        };
        let join = |parts: &[&str]| {
            parts
                .iter()
                .filter(|p| !p.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" · ")
        };
        let initial = |text: &str, fallback: &str| {
            text.chars()
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| fallback.to_string())
        };

        // Account cards list provider calendars only. The On this PC row arrives with the
        // editor design (ADR 0017); until then it would land in the Windows card.
        let items: Vec<CalendarSourceItem> = self
            .provider
            .sources
            .iter()
            .filter(|s| s.id != lightcal::local_events::SOURCE_ID)
            .map(|s| CalendarSourceItem {
                id: s.id.clone().into(),
                name: s.name.clone().into(),
                account: s.account_label.clone().into(),
                swatch: mark_color(&s.color_hex),
                checked: self.prefs.selected_calendar_ids.contains(&s.id),
                removable: s.id.starts_with("ics:"),
            })
            .collect();
        let SourceGroups { ics, windows, .. } = split_sources(&items);
        let multi = lightcal::i18n::multi_account_text(locale);
        let can_refresh = ui.get_can_refresh_calendars();
        let model = |list: Vec<CalendarSourceItem>| ModelRc::new(VecModel::from(list));
        let blank = AccountCardItem::default();

        // Populate account counts, limits, storage recovery card, and legacy prompt.
        let google_count = self
            .accounts
            .iter()
            .filter(|a| a.provider == RefreshProvider::Google)
            .count();
        let outlook_count = self
            .accounts
            .iter()
            .filter(|a| a.provider == RefreshProvider::Microsoft)
            .count();
        ui.set_google_account_count(google_count as i32);
        ui.set_outlook_account_count(outlook_count as i32);
        ui.set_google_at_limit(google_count >= lightcal::calendars::MAX_ACCOUNTS_PER_PROVIDER);
        ui.set_outlook_at_limit(outlook_count >= lightcal::calendars::MAX_ACCOUNTS_PER_PROVIDER);
        ui.set_google_limit_desc(multi.limit_reached.into());
        ui.set_outlook_limit_desc(multi.limit_reached.into());
        ui.set_expand_label(multi.expand_label.into());
        ui.set_collapse_label(multi.collapse_label.into());
        ui.set_storage_card(build_storage_card(
            locale,
            macos,
            self.storage_issue.as_ref(),
            self.decrypt_failures_in_process,
            &self.storage_start_over,
        ));
        ui.set_legacy_add_prompt(build_legacy_add_prompt(
            locale,
            self.pending_legacy_add_choice,
        ));

        let shown_accounts = &self.accounts;
        let total_cards = self.total_account_cards();
        let mut cards = Vec::new();

        // Outlook accounts first, then Google accounts, each in saved list order (ADR 0018).
        for provider_order in [RefreshProvider::Microsoft, RefreshProvider::Google] {
            for acc in shown_accounts
                .iter()
                .filter(|a| a.provider == provider_order)
            {
                let card_id = acc.card_id();
                let acc_sources = sources_for_account(&items, acc.provider, &acc.key);
                let checked_count = acc_sources.iter().filter(|s| s.checked).count();
                let total_sources = acc_sources.len();
                let all_checked = total_sources > 0 && checked_count == total_sources;
                let (provider_kind, provider_short, fallback_title, fallback_initial) =
                    match acc.provider {
                        RefreshProvider::Microsoft => ("outlook", "Outlook", st.outlook_title, "O"),
                        RefreshProvider::Google => ("google", "Google", st.google_title, "G"),
                    };
                let label = acc.label.as_deref().unwrap_or("");
                let checking = matches!(acc.state, Ms::Checking);
                let is_connected = matches!(acc.state, Ms::Connected { .. });
                let is_expired = matches!(acc.state, Ms::NeedsSignIn);
                let error_offline = looks_offline(&acc.error);
                let offline = (matches!(acc.state, Ms::Unavailable { .. }) && acc.error.is_empty())
                    || error_offline;
                let fresh = if is_connected && !offline {
                    updated.as_deref().unwrap_or("")
                } else {
                    ""
                };
                let count_part = if total_sources > 0 {
                    lightcal::i18n::format_checked_count(locale, checked_count, total_sources)
                } else {
                    String::new()
                };
                let title = if !label.is_empty() {
                    label
                } else {
                    fallback_title
                };
                let detail = if checking {
                    join(&[provider_short, st.checking_account])
                } else if is_expired {
                    join(&[provider_short, &count_part])
                } else {
                    join(&[provider_short, &count_part, fresh])
                };

                let (notice_kind, notice, action, secondary_action, notice_offline) =
                    if let Some(inline) = &acc.inline_notice {
                        match inline {
                            CardInlineNotice::DuplicateUpdated => (
                                3,
                                multi.already_connected_updated.to_string(),
                                multi.ok.to_string(),
                                String::new(),
                                false,
                            ),
                            CardInlineNotice::DifferentAccount => (
                                2,
                                multi.different_account_chosen.to_string(),
                                st.try_again.to_string(),
                                String::new(),
                                false,
                            ),
                            CardInlineNotice::AlreadyOnOtherCard => (
                                2,
                                multi.already_on_another_card.to_string(),
                                st.try_again.to_string(),
                                String::new(),
                                false,
                            ),
                            CardInlineNotice::CalendarRequestFailed => (
                                2,
                                multi.calendar_request_failed.to_string(),
                                st.try_again.to_string(),
                                String::new(),
                                false,
                            ),
                            CardInlineNotice::NoCalendarToRead => (
                                2,
                                multi.no_calendar_to_read.to_string(),
                                st.try_again.to_string(),
                                String::new(),
                                false,
                            ),
                            CardInlineNotice::LegacyConfirm { address } => (
                                4,
                                lightcal::i18n::format_legacy_confirm(locale, address),
                                multi.keep.to_string(),
                                st.cancel.to_string(),
                                false,
                            ),
                        }
                    } else if is_expired {
                        (
                            2,
                            st.access_expired.to_string(),
                            st.sign_in.to_string(),
                            String::new(),
                            false,
                        )
                    } else if matches!(acc.state, Ms::Unavailable { .. })
                        && (acc.error.is_empty() || error_offline)
                    {
                        (1, offline_text.clone(), String::new(), String::new(), true)
                    } else if !acc.error.is_empty() {
                        (
                            1,
                            lightcal::i18n::CalendarError::from(acc.error.as_str()).render(locale),
                            String::new(),
                            String::new(),
                            error_offline,
                        )
                    } else {
                        (0, String::new(), String::new(), String::new(), false)
                    };

                let collapsible = total_sources > 0;
                let collapsed = if collapsible {
                    resolve_card_collapsed(&card_id, total_cards, &self.card_expanded)
                } else {
                    false
                };

                cards.push(AccountCardItem {
                    id: card_id.into(),
                    provider_kind: provider_kind.into(),
                    title: title.into(),
                    initial: initial(label, fallback_initial).into(),
                    detail: detail.into(),
                    collapsed,
                    collapsible,
                    notice: notice.into(),
                    notice_kind,
                    notice_offline,
                    action_label: action.into(),
                    secondary_action_label: secondary_action.into(),
                    can_refresh,
                    can_reconnect: true,
                    reconnect_label: multi.sign_in_again.into(),
                    can_bulk_toggle: total_sources > 1,
                    bulk_toggle_label: if all_checked {
                        multi.hide_all
                    } else {
                        multi.show_all
                    }
                    .into(),
                    bulk_toggle_select_all: !all_checked,
                    can_disconnect: acc.state.can_disconnect(),
                    disconnect_label: st.disconnect.into(),
                    empty_text: if acc_sources.is_empty() && is_connected {
                        st.no_calendars.into()
                    } else {
                        "".into()
                    },
                    sources: model(acc_sources),
                });
            }
        }

        for source in ics.iter() {
            let error = self
                .ics_feed_errors
                .get(source.id.as_str())
                .map(String::as_str)
                .unwrap_or("");
            cards.push(AccountCardItem {
                id: source.id.clone(),
                provider_kind: "ics".into(),
                title: source.name.clone(),
                initial: initial(source.name.as_str(), "I").into(),
                detail: join(&[st.ics_detail, updated.as_deref().unwrap_or("")]).into(),
                collapsed: false,
                collapsible: false,
                notice: lightcal::i18n::CalendarError::from(error)
                    .render(locale)
                    .into(),
                notice_kind: if error.is_empty() { 0 } else { 1 },
                action_label: "".into(),
                can_refresh,
                can_disconnect: true,
                disconnect_label: st.disconnect.into(),
                sources: model(vec![source.clone()]),
                ..blank.clone()
            });
        }

        if self.prefs.windows_calendars_enabled
            || !windows.is_empty()
            || self.calendars_access_denied
        {
            let denied = self.calendars_access_denied;
            let native_checked = windows.iter().filter(|s| s.checked).count();
            let native_total = windows.len();
            let native_all_checked = native_total > 0 && native_checked == native_total;
            let native_collapsible = native_total > 0;
            let native_collapsed = if native_collapsible {
                resolve_card_collapsed("windows", total_cards, &self.card_expanded)
            } else {
                false
            };
            let native_count = if native_total > 0 {
                lightcal::i18n::format_checked_count(locale, native_checked, native_total)
            } else {
                String::new()
            };
            cards.push(AccountCardItem {
                id: "windows".into(),
                provider_kind: "windows".into(),
                title: if macos {
                    lightcal::i18n::mac_calendars_title(locale).into()
                } else {
                    st.windows_title.into()
                },
                initial: if macos { "M" } else { "W" }.into(),
                detail: join(&[
                    if macos {
                        lightcal::i18n::mac_labels(locale)[5]
                    } else {
                        st.windows_detail
                    },
                    &native_count,
                    if denied {
                        ""
                    } else {
                        updated.as_deref().unwrap_or("")
                    },
                ])
                .into(),
                collapsed: native_collapsed,
                collapsible: native_collapsible,
                notice: if !denied {
                    ""
                } else if macos {
                    lightcal::i18n::mac_calendar_access_denied(locale)
                } else {
                    st.access_denied
                }
                .into(),
                notice_kind: if denied { 2 } else { 0 },
                action_label: st.open_privacy.into(),
                can_refresh,
                can_bulk_toggle: native_total > 1,
                bulk_toggle_label: if native_all_checked {
                    multi.hide_all
                } else {
                    multi.show_all
                }
                .into(),
                bulk_toggle_select_all: !native_all_checked,
                can_disconnect: true,
                disconnect_label: st.turn_off.into(),
                empty_text: if windows.is_empty() && !denied {
                    st.no_calendars.into()
                } else {
                    "".into()
                },
                sources: model(windows.clone()),
                ..blank.clone()
            });
        }

        // A provider-wide failure (slow refresh, worker error) is a quiet line,
        // attached only when no individual card already shows an error/notice so
        // one account's failure never bleeds onto a healthy sibling card.
        if cards.iter().all(|card| card.notice_kind == 0) {
            if let lightcal::platform::ProviderStatus::ProviderUnavailable(message) =
                &self.provider.status
            {
                if let Some(card) = cards.first_mut() {
                    card.notice = lightcal::i18n::CalendarError::from(message.as_str())
                        .render(locale)
                        .into();
                    card.notice_kind = 1;
                }
            }
        }
        if cfg!(target_os = "macos") && cards.is_empty() && self.connection_message.is_empty() {
            if let lightcal::platform::ProviderStatus::ProviderUnavailable(message) =
                &self.provider.status
            {
                ui.set_connection_message(
                    lightcal::i18n::CalendarError::from(message.as_str())
                        .render(locale)
                        .into(),
                );
            }
        }
        ui.set_account_cards(ModelRc::new(VecModel::from(cards)));

        let keys: Vec<SharedString> = self
            .conflicting_shortcut
            .as_deref()
            .or(self.prefs.global_shortcut.as_deref())
            .map(|s| {
                s.split(" + ")
                    .map(|part| SharedString::from(display_shortcut_key(part, macos)))
                    .collect()
            })
            .unwrap_or_default();
        ui.set_shortcut_keys(ModelRc::new(VecModel::from(keys)));
        let shortcut_error = if self.shortcut_error.is_empty() {
            String::new()
        } else if let Some(candidate) = &self.conflicting_shortcut {
            let candidate_display = format_shortcut_for_display(candidate, macos);
            let previous_display = self
                .prefs
                .global_shortcut
                .as_deref()
                .map(|s| format_shortcut_for_display(s, macos));
            lightcal::i18n::shortcut_conflict_text(
                locale,
                &candidate_display,
                previous_display.as_deref(),
                self.shortcut_error.contains("in use"),
            )
        } else {
            self.shortcut_error.clone()
        };

        let configured = lightcal::installer::automatic_install_configured();
        ui.set_install_configured(configured);
        let quiet_note = if self.prefs.auto_check_updates {
            st.auto_note
        } else {
            st.manual_note
        };
        let (kind, short, title, note) = match &self.update_state {
            UpdateCheckState::Idle => (
                0,
                st.not_checked_short.to_string(),
                st.idle_title.to_string(),
                quiet_note.to_string(),
            ),
            UpdateCheckState::Checking => (
                2,
                st.checking_short.to_string(),
                st.checking_title.to_string(),
                quiet_note.to_string(),
            ),
            UpdateCheckState::UpToDate { .. } => (
                1,
                st.up_to_date_short.to_string(),
                st.up_to_date_title.to_string(),
                quiet_note.to_string(),
            ),
            UpdateCheckState::UpdateAvailable { latest_version, .. } => (
                3,
                lightcal::i18n::update_available_short(locale, latest_version),
                ui.get_update_ready_title_text().to_string(),
                if configured {
                    strings.update_ready_notes.to_string()
                } else {
                    st.release_page_note.to_string()
                },
            ),
            UpdateCheckState::NoStableRelease => (
                0,
                st.not_checked_short.to_string(),
                st.idle_title.to_string(),
                format_update_status(locale, &self.update_state),
            ),
            UpdateCheckState::Offline => (
                4,
                st.offline_short.to_string(),
                st.offline_title.to_string(),
                format_update_status(locale, &self.update_state),
            ),
            UpdateCheckState::Timeout
            | UpdateCheckState::RateLimited
            | UpdateCheckState::InvalidResponse(_) => (
                5,
                st.problem_short.to_string(),
                st.problem_title.to_string(),
                format_update_status(locale, &self.update_state),
            ),
        };
        let note = if lightcal::installer::package_managed() {
            ui.get_update_status_text().to_string()
        } else {
            note
        };

        ui.set_settings_strings(SettingsStrings {
            window_title: st.window_title.into(),
            close_label: st.close.into(),
            connected_accounts: st.connected_accounts.into(),
            add_account: st.add_account.into(),
            read_only_note: if macos {
                st.read_only_note
            } else {
                lightcal::i18n::local_settings_text(locale).accounts_read_only
            }
            .into(),
            connect_heading: st.connect_heading.into(),
            connect_note: st.connect_note.into(),
            google_title: st.google_title.into(),
            google_desc: st.google_desc.into(),
            outlook_title: st.outlook_title.into(),
            outlook_desc: st.outlook_desc.into(),
            ics_title: st.ics_title.into(),
            ics_desc: st.ics_desc.into(),
            windows_title: if macos {
                lightcal::i18n::mac_calendars_title(locale)
            } else {
                st.windows_title
            }
            .into(),
            windows_desc: st.windows_desc.into(),
            signing_title: lightcal::i18n::signing_in_title(
                locale,
                if self.active_sign_in.provider() == Some(RefreshProvider::Google) {
                    "Google"
                } else {
                    "Outlook"
                },
            )
            .into(),
            signing_note: st.signing_note.into(),
            open_browser_again: st.open_browser_again.into(),
            cancel: st.cancel.into(),
            ics_heading: st.ics_heading.into(),
            ics_field_label: st.ics_field_label.into(),
            ics_placeholder: st.ics_placeholder.into(),
            ics_privacy: st.ics_privacy.into(),
            subscribe: st.subscribe.into(),
            refresh_label: st.refresh.into(),
            more_label: st.more.into(),
            back_label: st.back.into(),
            no_selection_hint: if !items.is_empty() && items.iter().all(|item| !item.checked) {
                st.no_selection_hint.into()
            } else {
                "".into()
            },
            cancelled_text: st.cancelled_text.into(),
            try_again: st.try_again.into(),
            shortcut_recording: st.shortcut_recording.into(),
            shortcut_clear_label: st.shortcut_clear.into(),
            shortcut_error: shortcut_error.into(),
            update_short: short.into(),
            update_badge: match &self.update_state {
                UpdateCheckState::UpdateAvailable { latest_version, .. } => {
                    format!("v{}", latest_version.trim_start_matches('v')).into()
                }
                _ => "".into(),
            },
            update_kind: kind,
            app_update_button: if kind == 3 { st.details } else { st.check_now }.into(),
            about_tagline: lightcal::i18n::about_tagline(locale, macos).into(),
            about_status_title: title.into(),
            about_status_note: note.into(),
            view_release: st.view_release.into(),
            check_now: st.check_now.into(),
            github_title: st.github_title.into(),
            github_desc: st.github_desc.into(),
            koona_title: st.koona_title.into(),
            koona_desc: st.koona_desc.into(),
            sponsor_label: st.sponsor_label.into(),
            sponsor_monthly_title: st.sponsor_monthly_title.into(),
            sponsor_monthly_desc: st.sponsor_monthly_desc.into(),
            sponsor_once_title: st.sponsor_once_title.into(),
            sponsor_once_desc: st.sponsor_once_desc.into(),
            license_title: st.license_title.into(),
            license_desc: st.license_desc.into(),
            release_notes_title: st.release_notes_title.into(),
            release_notes_desc: st.release_notes_desc.into(),
            auto_check_label: st.auto_check_label.into(),
        });
    }
}

/// Whether a header change synced now happens in front of the user. Like the tray and
/// shortcut toggles it reads the native window, so hidden, taskbar-minimized and headless
/// (snapshots, tests without a native "Lightcal" window) all count as off screen.
fn popup_on_screen() -> bool {
    #[cfg(windows)]
    {
        lightcal::platform::windows::main_window_is_open() == Some(true)
    }
    #[cfg(target_os = "macos")]
    {
        lightcal::platform::macos::window_view().0
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        false
    }
}

fn show_application_window(ui: &AppWindow) {
    // Once Quit is waiting for local events to be written, nothing shows the window again.
    if QUITTING.with(std::cell::Cell::get) {
        return;
    }
    let was_open = application_window_is_open(ui);
    let _ = ui.show();
    // Showing places the window once; it is placed again only if that did not land.
    #[cfg(windows)]
    let placed = {
        let (lw, lh) = target_logical_size(ui.get_settings_open(), calendar_height(ui));
        let hwnd = lightcal::platform::windows::find_lightcal_hwnd();
        let placed = !hwnd.is_null()
            && unsafe { lightcal::platform::windows::show_and_restore_window(hwnd, lw, lh) };
        if !hwnd.is_null() {
            ensure_window_hooks(ui, hwnd);
        }
        placed
    };
    #[cfg(not(windows))]
    let placed = false;
    if placed {
        apply_window_chrome(ui);
    } else {
        sync_window_geometry(ui, ui.get_settings_open());
    }
    #[cfg(target_os = "macos")]
    {
        lightcal::platform::macos::attach(ui.window());
        apply_window_chrome(ui);
        lightcal::platform::macos::bring_to_foreground();
    }
    ui.invoke_focus_calendar_keys();
    wake_koi(ui);
    if !was_open && !ui.get_settings_open() {
        let gen = THANKS_SHOW_GEN.with(|slot| {
            let next = slot.get().wrapping_add(1);
            slot.set(next);
            next
        });
        let ui_weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(250), move || {
            if THANKS_SHOW_GEN.with(std::cell::Cell::get) != gen {
                return;
            }
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            if ui.get_settings_open() || !application_window_is_open(&ui) {
                return;
            }
            let today = current_local_date();
            let mut should_show = false;
            with_active_controller(&ui_weak, |c, _| {
                should_show = c.maybe_trigger_thanks_on(today);
            });
            if should_show {
                show_thanks_prompt(&ui_weak);
            }
        });
    }
}

fn hide_application_window(ui: &AppWindow) {
    THANKS_SHOW_GEN.with(|slot| slot.set(slot.get().wrapping_add(1)));
    #[cfg(target_os = "macos")]
    lightcal::platform::macos::cancel_transition(ui.window());
    // The window hides under the pointer (the header − button); without this the button
    // keeps its hover fill when the calendar opens again.
    ui.window()
        .dispatch_event(slint::platform::WindowEvent::PointerExited);
    hover_follow::clear_hover(ui);
    month_fade::settle_month_fade(ui);
    // Preserve the known working hide/show path for Slint's software renderer.
    let _ = ui.hide();
    #[cfg(windows)]
    // SAFETY: find_lightcal_hwnd returns this process's live window, or null.
    unsafe {
        lightcal::platform::windows::hide_native_window(
            lightcal::platform::windows::find_lightcal_hwnd(),
        );
    }
}

fn application_window_is_open(ui: &AppWindow) -> bool {
    #[cfg(windows)]
    if let Some(open) = lightcal::platform::windows::main_window_is_open() {
        return open;
    }
    ui.window().is_visible() && !ui.window().is_minimized()
}

#[cfg(any(target_os = "macos", test))]
fn next_minute_delay<Tz: chrono::TimeZone>(now: &chrono::DateTime<Tz>) -> std::time::Duration {
    let remaining = std::time::Duration::from_secs(60 - now.timestamp().rem_euclid(60) as u64)
        - std::time::Duration::from_nanos(now.timestamp_subsec_nanos().into());
    // Slint timers have millisecond resolution; round up to avoid an early tick.
    std::time::Duration::from_millis(remaining.as_nanos().div_ceil(1_000_000) as u64)
}

#[cfg(any(target_os = "macos", test))]
fn refresh_clock_ui(ctrl: &mut AppController, ui: &AppWindow, today: LocalDate) {
    ctrl.cal_state.update_today(today);
    if application_window_is_open(ui) {
        ctrl.sync_to_ui(ui);
    }
}

#[cfg(target_os = "macos")]
fn schedule_mac_minute_tick(
    timer: &Rc<slint::Timer>,
    ui: slint::Weak<AppWindow>,
    ctrl: std::rc::Weak<RefCell<AppController>>,
) {
    let weak_timer = Rc::downgrade(timer);
    timer.start(
        slint::TimerMode::SingleShot,
        next_minute_delay(&chrono::Local::now()),
        move || {
            let (Some(timer), Some(ui_window), Some(controller)) =
                (weak_timer.upgrade(), ui.upgrade(), ctrl.upgrade())
            else {
                return;
            };
            refresh_clock_ui(
                &mut controller.borrow_mut(),
                &ui_window,
                current_local_date(),
            );
            // Realign after wake or delayed dispatch. No provider query is issued.
            schedule_mac_minute_tick(&timer, ui.clone(), ctrl.clone());
        },
    );
}

/// How long display and setting changes must stop before an open window moves to the tray.
#[cfg(any(windows, test))]
const REANCHOR_QUIET: std::time::Duration = std::time::Duration::from_millis(100);

/// Runs `run` once `REANCHOR_QUIET` has passed since the last call: each call restarts the
/// one re-anchor timer, so a burst of display and setting changes runs only the last `run`,
/// once, after the burst.
#[cfg(any(windows, test))]
fn after_display_quiet(run: impl FnMut() + 'static) {
    thread_local! {
        static REANCHOR: slint::Timer = slint::Timer::default();
    }
    REANCHOR.with(|timer| timer.start(slint::TimerMode::SingleShot, REANCHOR_QUIET, run));
}

/// Moves an open window back to the tray `REANCHOR_QUIET` after the last of a burst of
/// display and setting changes.
#[cfg(windows)]
fn schedule_reanchor(ui_weak: slint::Weak<AppWindow>) {
    after_display_quiet(move || {
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        if !application_window_is_open(&ui) {
            return;
        }
        let (w, h) = target_logical_size(ui.get_settings_open(), calendar_height(&ui));
        let hwnd = lightcal::platform::windows::find_lightcal_hwnd();
        // SAFETY: find_lightcal_hwnd returns this process's live window, or null, which the
        // call ignores. A window already in place is left alone.
        if !unsafe { lightcal::platform::windows::position_window_by_tray(hwnd, w, h) } {
            sync_window_geometry(&ui, ui.get_settings_open());
        }
    });
}

/// Attaches the restore repaint and the taskbar preview (`WindowHooks`) to the native window,
/// and asks DWM for custom previews again on each show in case it refused or forgot them.
#[cfg(windows)]
fn ensure_window_hooks(ui: &AppWindow, hwnd: windows_sys::Win32::Foundation::HWND) {
    let restore_ui = ui.as_weak();
    let snapshot_ui = ui.as_weak();
    let wake_ui = ui.as_weak();
    let display_ui = ui.as_weak();
    let install = |hwnd| {
        // SAFETY: `hwnd` is this process's live application window, owned by the UI thread.
        unsafe {
            lightcal::platform::windows::taskbar::WindowHooks::install(
                hwnd,
                move || {
                    // Runs before the restored window paints, so its first frame is complete.
                    if let Some(ui) = restore_ui.upgrade() {
                        request_full_repaint(&ui);
                    }
                },
                move || {
                    let ui = snapshot_ui.upgrade()?;
                    if ui.get_settings_open() {
                        return None;
                    }
                    ui.window().take_snapshot().ok()
                },
            )
            .inspect(|hooks| {
                // Activation, setting, session and display changes re-check the koi, deferred
                // out of the window procedure so the check sees the new state.
                hooks.set_on_wake(move || {
                    let ui_weak = wake_ui.clone();
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        if let Some(ui) = ui_weak.upgrade() {
                            // Animation effects may have just been switched.
                            ui.global::<Motion>()
                                .set_enabled(lightcal::platform::animation_effects_enabled());
                            wake_koi(&ui);
                        }
                    });
                });
                // The tray and window icons follow the shell's icon size and theme, redrawn
                // after the change is complete, like the koi. An open window moves to the
                // tray again, since the taskbar may have changed edge or monitor.
                hooks.set_on_display_change(move || {
                    lightcal::platform::windows::forget_shell_taskbar();
                    slint::Timer::single_shot(std::time::Duration::ZERO, || {
                        lightcal::platform::windows::icon::forget_small_icon_size();
                        sync_icons_if_idle();
                    });
                    schedule_reanchor(display_ui.clone());
                });
                hooks.subscribe_session_and_display();
            })
        }
    };
    // SAFETY: as above; `ensure` ignores a null handle.
    WINDOW_HOOKS.with(|slot| unsafe { slot.borrow_mut().ensure(hwnd, install) });
    // SAFETY: as above; `attach` ignores a null handle.
    WINDOW_ICON.with(|icon| unsafe { icon.borrow_mut().attach(hwnd) });
}

/// Makes the next frame repaint and present every pixel, not only the dirty regions.
#[cfg(any(windows, test))]
fn request_full_repaint(ui: &AppWindow) {
    ui.set_repaint_generation(ui.get_repaint_generation().wrapping_add(1) & i32::MAX);
    ui.window().request_redraw();
}

/// Requests DWM rounded corners, the system shadow and, with `LIGHTCAL_MICA=1`, the Mica
/// backdrop prototype (ADR 0011). Silently does nothing before the native window exists.
fn apply_window_chrome(ui: &AppWindow) {
    #[cfg(windows)]
    {
        use lightcal::platform::windows::{find_lightcal_hwnd, mica_requested, WindowChrome};
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;
        thread_local! {
            /// Last window handle and the (dark, mica) state applied to it.
            static APPLIED: std::cell::Cell<(isize, Option<(bool, bool)>)> =
                const { std::cell::Cell::new((0, None)) };
        }
        let (cached, applied) = APPLIED.with(|slot| slot.get());
        let mut hwnd = cached as windows_sys::Win32::Foundation::HWND;
        // SAFETY: IsWindow only checks whether the handle still names a window.
        if hwnd.is_null() || unsafe { IsWindow(hwnd) } == 0 {
            hwnd = find_lightcal_hwnd();
        }
        if hwnd.is_null() {
            return;
        }
        let state = (ui.get_dark_mode(), mica_requested());
        if hwnd as isize == cached && applied == Some(state) {
            return;
        }
        let chrome = WindowChrome {
            dark_mode: state.0,
            mica: state.1,
        };
        unsafe {
            lightcal::platform::windows::apply_window_chrome(hwnd, chrome);
        }
        APPLIED.with(|slot| slot.set((hwnd as isize, Some(state))));
    }
    #[cfg(target_os = "macos")]
    {
        #[cfg(not(test))]
        lightcal::platform::macos::set_appearance(ui.get_dark_mode());
        #[cfg(test)]
        let _ = ui;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = ui;
}

/// What the tray and window icons are drawn from. A mode keeps only the inputs it draws,
/// so the date icon is not rebuilt each minute.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct IconInputs {
    mode: TrayIconMode,
    monochrome: bool,
    day: u8,
    weekday: Option<Weekday>,
    hour_min: Option<(u8, u8)>,
    time_format: TimeFormat,
    dark_taskbar: bool,
    /// The shell's small-icon size, which follows the taskbar's DPI: the tray icon and the
    /// window's small icon.
    small_size: u32,
}

#[cfg(windows)]
impl IconInputs {
    fn new(
        mode: TrayIconMode,
        monochrome: bool,
        day: u8,
        weekday: Weekday,
        hour_min: (u8, u8),
        time_format: TimeFormat,
        dark_taskbar: bool,
    ) -> Self {
        Self {
            mode,
            monochrome,
            day,
            weekday: (mode == TrayIconMode::WeekdayAndDate).then_some(weekday),
            hour_min: (mode == TrayIconMode::TimeAndDate).then_some(hour_min),
            time_format: if mode == TrayIconMode::TimeAndDate {
                time_format
            } else {
                TimeFormat::default()
            },
            dark_taskbar,
            small_size: native_small_icon_size(),
        }
    }

    fn render(&self, size: u32) -> IconPixels {
        IconPixels {
            rgba: render_squircle_icon_generic(
                size as usize,
                self.mode,
                self.monochrome,
                self.day,
                self.weekday.unwrap_or(Weekday::Monday),
                self.hour_min.unwrap_or((0, 0)),
                self.time_format,
                self.dark_taskbar,
            ),
            size,
        }
    }
}

/// Shows the rendered icon in Alt+Tab and on an unpinned taskbar button; see `WindowIcon`.
/// The icon is rendered again only when one of its inputs changes.
#[cfg(windows)]
fn set_native_window_icon(inputs: IconInputs) {
    let hwnd = lightcal::platform::windows::find_lightcal_hwnd();
    // SAFETY: `find_lightcal_hwnd` returns null or this thread's live application window.
    WINDOW_ICON.with(|icon| unsafe {
        icon.borrow_mut().update(hwnd, inputs, || {
            (inputs.render(64), inputs.render(inputs.small_size))
        })
    });
}

/// What the tray shows after offering it `inputs` while it shows `shown`: `send` runs
/// only when they differ, and the new inputs are recorded only if it succeeds, so a failed
/// update is retried on the next sync.
#[cfg(windows)]
fn sync_tray(
    shown: Option<IconInputs>,
    inputs: IconInputs,
    send: impl FnOnce() -> bool,
) -> Option<IconInputs> {
    if shown == Some(inputs) || send() {
        Some(inputs)
    } else {
        shown
    }
}

/// The tray image for `inputs`, drawn at the shell's exact small-icon size so Windows does
/// not resample it and blur the numerals (ADR 0010).
#[cfg(windows)]
fn tray_icon_image(inputs: IconInputs) -> Option<tray_icon::Icon> {
    let small = inputs.render(inputs.small_size);
    tray_icon::Icon::from_rgba(small.rgba, small.size, small.size).ok()
}

/// Redraws the icons unless the controller is borrowed, as it is while a controller
/// callback runs a nested message loop (a menu or dialog) in which this timer can fire.
/// A skipped refresh is caught up by the next UI sync.
#[cfg(windows)]
fn sync_icons_if_idle() {
    let ctrl = ACTIVE_CONTROLLER.with(|active| active.borrow().as_ref().and_then(|c| c.upgrade()));
    if let Some(ctrl) = ctrl {
        if let Ok(ctrl) = ctrl.try_borrow() {
            ctrl.sync_icons(chrono::Local::now());
        }
    }
}

#[cfg(windows)]
fn invalidate_taskbar_preview() {
    WINDOW_HOOKS.with(|slot| slot.borrow().invalidate_preview());
}

fn ctrl_release_url(ui_weak: &slint::Weak<AppWindow>) -> String {
    let mut url = lightcal::updater::DEFAULT_RELEASE_PAGE.to_string();
    with_active_controller(ui_weak, |ctrl, _| {
        if let UpdateCheckState::UpdateAvailable { release_url, .. } = &ctrl.update_state {
            url = release_url.clone();
        }
    });
    url
}

fn open_browser_link(url: &str) {
    if is_allowed_external_link(url) {
        #[cfg(windows)]
        open_allowed_browser_link(url);
        #[cfg(target_os = "macos")]
        lightcal::platform::macos::open_url(url);
    }
}

#[cfg(windows)]
fn open_allowed_browser_link(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide_url: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_open: Vec<u16> = "open\0".encode_utf16().collect();
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            wide_open.as_ptr(),
            wide_url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Handles to the tray context-menu items, so a language change can relabel them.
#[cfg(windows)]
pub(crate) struct TrayMenuItems {
    open: muda::MenuItem,
    today: muda::MenuItem,
    settings: muda::MenuItem,
    sponsor: muda::MenuItem,
    exit: muda::MenuItem,
    /// Locale the labels currently show; relabeling is skipped while it matches.
    locale: std::cell::Cell<LocaleCode>,
}

#[cfg(windows)]
impl TrayMenuItems {
    /// Items labeled for `locale`, not yet attached to a menu (tests and headless renders).
    pub(crate) fn new(locale: LocaleCode) -> Self {
        let labels = lightcal::i18n::tray_menu_copy(locale);
        Self {
            open: muda::MenuItem::new(labels.open, true, None),
            today: muda::MenuItem::new(lightcal::i18n::catalog(locale).today_button, true, None),
            settings: muda::MenuItem::new(labels.settings, true, None),
            sponsor: muda::MenuItem::new(labels.sponsor, true, None),
            exit: muda::MenuItem::new(labels.exit, true, None),
            locale: std::cell::Cell::new(locale),
        }
    }

    fn relabel(&self, locale: LocaleCode) {
        if self.locale.get() == locale {
            return;
        }
        let labels = lightcal::i18n::tray_menu_copy(locale);
        self.open.set_text(labels.open);
        self.today
            .set_text(lightcal::i18n::catalog(locale).today_button);
        self.settings.set_text(labels.settings);
        self.sponsor.set_text(labels.sponsor);
        self.exit.set_text(labels.exit);
        self.locale.set(locale);
    }
}

thread_local! {
    #[cfg(windows)]
    static WINDOW_HOOKS: RefCell<lightcal::platform::windows::taskbar::WindowHookSlot> = const { RefCell::new(lightcal::platform::windows::taskbar::WindowHookSlot::new()) };
    #[cfg(windows)]
    static WINDOW_ICON: RefCell<WindowIcon<IconInputs>> = const { RefCell::new(WindowIcon::new()) };
    /// What the icons were last synced to; see `AppController::sync_icons`.
    #[cfg(windows)]
    static SYNCED_ICONS: std::cell::Cell<Option<IconInputs>> = const { std::cell::Cell::new(None) };
    static ACTIVE_CONTROLLER: std::cell::RefCell<Option<std::rc::Weak<std::cell::RefCell<AppController>>>> = const { std::cell::RefCell::new(None) };
    static ACTIVE_UI: std::cell::RefCell<Option<slint::Weak<AppWindow>>> = const { std::cell::RefCell::new(None) };
}

/// The events lock, held until the process exits (ADR 0017).
static LOCAL_EVENTS_LOCK: std::sync::OnceLock<lightcal::local_events::EventsLock> =
    std::sync::OnceLock::new();
/// Set once the events lock is held, so a slow file read is not reported as locked.
static LOCAL_EVENTS_LOCK_TAKEN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// Polls the local events writer while Quit waits for it.
    #[cfg(any(not(target_os = "macos"), test))]
    static QUIT_WAIT: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
    /// Set when Quit starts waiting; the window is not shown again.
    static QUITTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The single-instance lock, dropped early when Quit waits for a write (ADR 0017).
    static SINGLE_INSTANCE: RefCell<Option<SingleInstanceGuard>> = const { RefCell::new(None) };
    /// The hidden window that hears sign-out and shutdown, alive while the app runs.
    #[cfg(windows)]
    static SESSION_END: RefCell<Option<lightcal::platform::windows::SessionEndWatch>> = const { RefCell::new(None) };
}

/// How long sign-out or shutdown waits for the local events writer's last attempt.
#[cfg(any(windows, test))]
const SESSION_END_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// At sign-out or shutdown, waits at most `SESSION_END_WAIT` for the writer's last
/// attempt; true when nothing is left unsaved. A failed write waiting out its backoff is
/// tried once more at once. This is the one place the UI thread waits on disk: the
/// process ends right after (ADR 0017).
#[cfg(any(windows, test))]
fn wait_for_writes_at_session_end(writer: Option<&lightcal::local_events::Writer>) -> bool {
    writer.is_none_or(|w| {
        w.retry_now();
        w.wait_saved(SESSION_END_WAIT)
    })
}

/// The writer of the running controller, if any. Uses `try_borrow`, as Windows may send
/// `WM_ENDSESSION` while the controller is borrowed by a nested message loop.
#[cfg(windows)]
fn session_end_writer() -> Option<lightcal::local_events::Writer> {
    let ctrl = active_controller()?;
    let ctrl = ctrl.try_borrow().ok()?;
    ctrl.local_writer.clone()
}

/// The running controller, if any.
fn active_controller() -> Option<Rc<RefCell<AppController>>> {
    ACTIVE_CONTROLLER.with(|c| c.borrow().as_ref()?.upgrade())
}

/// Takes the events lock and loads local events on a background thread. Local events show
/// as loading meanwhile, and as unavailable after 3 s; the wait goes on and they load as
/// soon as the lock is free.
/// With `cannot_save`, the writer did not start and the events load read-only.
fn start_local_events_load(
    ui_weak: slint::Weak<AppWindow>,
    dir: std::path::PathBuf,
    cannot_save: Option<String>,
) {
    let timeout_weak = ui_weak.clone();
    slint::Timer::single_shot(std::time::Duration::from_secs(3), move || {
        with_active_controller(&timeout_weak, |c, w| {
            let lock_taken = LOCAL_EVENTS_LOCK_TAKEN.load(std::sync::atomic::Ordering::Acquire);
            if c.local_lock_timeout(lock_taken) {
                c.sync_to_ui(w);
            }
        });
    });
    let spawned = std::thread::Builder::new()
        .name("lightcal-local-events-load".into())
        .spawn(move || {
            use lightcal::local_events::{EventsLock, Loaded, LocalEvents, Storage, Unavailable};
            let loaded = match EventsLock::acquire(&dir) {
                Ok(lock) => {
                    let _ = LOCAL_EVENTS_LOCK.set(lock);
                    LOCAL_EVENTS_LOCK_TAKEN.store(true, std::sync::atomic::Ordering::Release);
                    Storage::new(&dir).load()
                }
                // Without the lock nothing may be read or written: never Start over.
                Err(error) => Loaded::unavailable(Unavailable::NoLock {
                    error: error.to_string(),
                }),
            };
            // Built here, off the UI thread.
            let mut local = LocalEvents::from_loaded(loaded);
            if let Some(error) = cannot_save {
                local.mark_cannot_save(error);
            }
            let _ = slint::invoke_from_event_loop(move || {
                with_active_controller(&ui_weak, |c, w| {
                    c.apply_local_events(local);
                    c.sync_to_ui(w);
                });
            });
        });
    if spawned.is_err() {
        eprintln!("Lightcal: could not start loading local events");
    }
}

/// Shows a writer's outcome on the On this PC card.
fn apply_local_write_report(report: lightcal::local_events::WriteReport) {
    let Some(weak) = ACTIVE_UI.with(|u| u.borrow().clone()) else {
        return;
    };
    with_active_controller(&weak, |c, w| {
        c.local_save_error = match report {
            lightcal::local_events::WriteReport::Saved => None,
            lightcal::local_events::WriteReport::Failed(error) => Some(error),
        };
        c.sync_to_ui(w);
    });
}

/// The open Quit prompt and what Quit anyway goes on to do, kept together so neither can
/// outlive the other.
#[cfg(any(not(target_os = "macos"), test))]
struct QuitAsk {
    prompt: QuitPrompt,
    proceed: Rc<dyn Fn()>,
}

#[cfg(any(not(target_os = "macos"), test))]
thread_local! {
    static QUIT_ASK: RefCell<Option<QuitAsk>> = const { RefCell::new(None) };
}

/// Hides the Quit prompt and frees it, with its next action, once the event that closed
/// it has finished; it is never dropped inside one of its own callbacks. Returns the
/// action, for Quit anyway.
#[cfg(any(not(target_os = "macos"), test))]
fn close_quit_prompt() -> Option<Rc<dyn Fn()>> {
    let open = QUIT_ASK.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|ask| (ask.prompt.clone_strong(), ask.proceed.clone()))
    });
    // Hidden after the borrow ends, for the same reason as `show` above.
    let proceed = open.map(|(prompt, proceed)| {
        let _ = prompt.hide();
        proceed
    });
    slint::Timer::single_shot(std::time::Duration::ZERO, || {
        QUIT_ASK.with(|slot| {
            let mut slot = slot.borrow_mut();
            // Shown again meanwhile (a second Quit): keep it.
            if slot
                .as_ref()
                .is_some_and(|ask| !ask.prompt.window().is_visible())
            {
                slot.take();
            }
        });
    });
    proceed
}

/// Quit after a failed save: asks first, before anything blocks (ADR 0017). Keep
/// Lightcal open closes the prompt; Quit anyway runs `proceed`: the usual quit, or the
/// update install that ends with one.
#[cfg(not(target_os = "macos"))]
fn show_quit_prompt(ui_weak: &slint::Weak<AppWindow>, proceed: Rc<dyn Fn()>) {
    // A second Quit while the prompt is open brings that prompt back, with this action.
    let open = QUIT_ASK.with(|slot| {
        let mut slot = slot.borrow_mut();
        let ask = slot.as_mut()?;
        ask.proceed = proceed.clone();
        Some(ask.prompt.clone_strong())
    });
    // Shown after the borrow ends: showing can dispatch window events that reach it.
    if open.is_some_and(|prompt| prompt.show().is_ok()) {
        return;
    }
    let Some(ui) = ui_weak.upgrade() else {
        let _ = slint::quit_event_loop();
        return;
    };
    let Ok(prompt) = QuitPrompt::new() else {
        // Without the prompt the choice cannot be offered; quitting stays possible.
        proceed();
        return;
    };
    let text = {
        let mut locale = LocaleCode::En;
        with_active_controller(ui_weak, |c, _| locale = c.prefs.locale());
        lightcal::i18n::local_settings_text(locale)
    };
    let theme = ui.global::<Theme>();
    prompt.global::<Theme>().set_dark(theme.get_dark());
    prompt
        .global::<Theme>()
        .set_font_family(theme.get_font_family());
    prompt.set_heading(text.quit_title.into());
    prompt.set_body(text.quit_text.into());
    prompt.set_quit_label(text.quit_anyway.into());
    prompt.set_keep_label(text.keep_open.into());
    open_quit_prompt(prompt, proceed);
}

/// Wires the prompt's answers, shows it and keeps it with its next action.
#[cfg(any(not(target_os = "macos"), test))]
fn open_quit_prompt(prompt: QuitPrompt, proceed: Rc<dyn Fn()>) {
    prompt.on_keep_open(|| {
        close_quit_prompt();
    });
    // The close button keeps Lightcal open, like Escape.
    prompt.window().on_close_requested(|| {
        close_quit_prompt();
        slint::CloseRequestResponse::HideWindow
    });
    prompt.on_quit_anyway(|| {
        if let Some(proceed) = close_quit_prompt() {
            proceed();
        }
    });
    let _ = prompt.show();
    QUIT_ASK.with(|slot| *slot.borrow_mut() = Some(QuitAsk { prompt, proceed }));
}

thread_local! {
    static THANKS_PROMPT: RefCell<Option<ThanksPrompt>> = const { RefCell::new(None) };
    static THANKS_SHOW_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub(crate) fn populate_thanks_prompt(prompt: &ThanksPrompt, locale: LocaleCode) {
    let text = lightcal::i18n::thanks_text(locale);
    prompt.set_window_title(text.window_title.into());
    prompt.set_heading(text.heading.into());
    prompt.set_body_1(text.body_1.into());
    prompt.set_body_2(text.body_2.into());
    prompt.set_star_label(text.star_label.into());
    prompt.set_feedback_label(text.feedback_label.into());
    prompt.set_reddit_label(text.reddit_label.into());
    prompt.set_share_heading(text.share_heading.into());
    prompt.set_copy_label(text.copy_label.into());
    prompt.set_copied_label(text.copied_label.into());
    prompt.set_once_note(text.once_note.into());
    prompt.set_sponsor_label(text.sponsor_label.into());
    prompt.set_close_label(text.close_label.into());
}

fn close_thanks_prompt() {
    let open = THANKS_PROMPT.with(|slot| slot.borrow().as_ref().map(ThanksPrompt::clone_strong));
    if let Some(prompt) = open {
        let _ = prompt.hide();
    }
    slint::Timer::single_shot(std::time::Duration::ZERO, || {
        THANKS_PROMPT.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot
                .as_ref()
                .is_some_and(|prompt| !prompt.window().is_visible())
            {
                slot.take();
            }
        });
    });
}

fn show_thanks_prompt(ui_weak: &slint::Weak<AppWindow>) {
    let Some(ui) = ui_weak.upgrade() else {
        return;
    };
    let theme = ui.global::<Theme>();
    let dark = theme.get_dark();
    let font_family = theme.get_font_family();
    let existing =
        THANKS_PROMPT.with(|slot| slot.borrow().as_ref().map(ThanksPrompt::clone_strong));
    if let Some(prompt) = existing {
        prompt.global::<Theme>().set_dark(dark);
        prompt
            .global::<Theme>()
            .set_font_family(font_family.clone());
        if prompt.show().is_ok() {
            #[cfg(windows)]
            lightcal::platform::windows::apply_titlebar_dark_mode_by_title(
                &prompt.get_window_title(),
                dark,
            );
            return;
        }
    }
    let Ok(prompt) = ThanksPrompt::new() else {
        return;
    };
    let mut locale = LocaleCode::En;
    with_active_controller(ui_weak, |c, _| locale = c.prefs.locale());
    prompt.global::<Theme>().set_dark(dark);
    prompt.global::<Theme>().set_font_family(font_family);
    open_thanks_prompt(prompt, locale);
}

fn open_thanks_prompt(prompt: ThanksPrompt, locale: LocaleCode) {
    populate_thanks_prompt(&prompt, locale);
    let share_text = lightcal::i18n::thanks_text(locale).share_text;
    prompt.on_star(|| {
        open_browser_link(lightcal::updater::GITHUB_REPO_URL);
    });
    prompt.on_feedback(|| {
        open_browser_link(lightcal::updater::FEEDBACK_URL);
    });
    prompt.on_reddit(|| {
        open_browser_link(lightcal::updater::REDDIT_POST_URL);
    });
    prompt.on_share_telegram(move || {
        let url = lightcal::updater::telegram_share_url(share_text);
        open_browser_link(&url);
    });
    prompt.on_share_x(move || {
        let url = lightcal::updater::x_share_url(share_text);
        open_browser_link(&url);
    });
    let copy_gen = std::rc::Rc::new(std::cell::Cell::new(0u64));
    let weak = prompt.as_weak();
    prompt.on_copy_link(move || {
        if lightcal::platform::windows::clipboard::copy_text(lightcal::updater::SHARE_URL).is_err()
        {
            return;
        }
        let next = copy_gen.get().wrapping_add(1);
        copy_gen.set(next);
        if let Some(p) = weak.upgrade() {
            p.set_link_copied(true);
        }
        let gen = std::rc::Rc::clone(&copy_gen);
        let weak_timer = weak.clone();
        slint::Timer::single_shot(std::time::Duration::from_millis(1500), move || {
            if gen.get() == next {
                if let Some(p) = weak_timer.upgrade() {
                    p.set_link_copied(false);
                }
            }
        });
    });
    prompt.on_sponsor(|| {
        open_browser_link(lightcal::updater::SPONSOR_URL);
    });
    prompt.on_dismiss(|| {
        close_thanks_prompt();
    });
    prompt.window().on_close_requested(|| {
        close_thanks_prompt();
        slint::CloseRequestResponse::HideWindow
    });
    let _ = prompt.show();
    #[cfg(windows)]
    lightcal::platform::windows::apply_titlebar_dark_mode_by_title(
        &prompt.get_window_title(),
        prompt.global::<Theme>().get_dark(),
    );
    THANKS_PROMPT.with(|slot| *slot.borrow_mut() = Some(prompt));
}

impl AppController {
    pub(crate) fn maybe_trigger_thanks_on(&self, today: calendar_core::LocalDate) -> bool {
        if self.settings_open || QUITTING.with(std::cell::Cell::get) {
            return false;
        }
        self.thanks_store
            .as_ref()
            .is_some_and(|store| store.record_open_and_should_show(today))
    }
}

#[cfg(any(not(target_os = "macos"), test))]
impl AppController {
    /// Quit asks first when the last local event write failed and is still unsaved.
    pub(crate) fn quit_needs_prompt(&self) -> bool {
        self.local_writer
            .as_ref()
            .is_some_and(lightcal::local_events::Writer::last_write_failed)
    }
}

/// Quit, unless the last local event write failed: then the Quit prompt asks first.
/// Called from the tray's Quit item, which exists on Windows only.
#[cfg(windows)]
fn request_quit(ui_weak: &slint::Weak<AppWindow>) {
    let mut failed = false;
    with_active_controller(ui_weak, |c, _| failed = c.quit_needs_prompt());
    if failed {
        let weak = ui_weak.clone();
        show_quit_prompt(
            ui_weak,
            Rc::new(move || quit_after_writes(&weak, QuitKind::User)),
        );
    } else {
        quit_after_writes(ui_weak, QuitKind::User);
    }
}

/// Why Lightcal quits, which decides whether a new launch may start while it exits.
#[cfg(any(not(target_os = "macos"), test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QuitKind {
    /// The user's Quit: a relaunch starts normally while a write finishes (ADR 0017).
    /// Only the tray's Quit item, which exists on Windows only, asks for it.
    #[cfg_attr(not(windows), allow(dead_code))]
    User,
    /// After launching the update installer, which waits for this process to exit and
    /// then replaces its executable. The single-instance lock stays held until then, so
    /// a launch meanwhile activates this process instead of running the old executable
    /// again.
    Update,
}

/// The first step of Quit's wait for `writer`, once the window and tray icon are hidden:
/// - the shortcut or a second launch no longer shows the window while Lightcal exits;
/// - for the user's Quit, the single-instance lock is released, so a new launch starts
///   normally. The events lock stays held until the process ends, so the new instance
///   waits for it in the background;
/// - a failed write waiting out its backoff is tried again at once, so the 2 s grace
///   period is spent on an attempt (after Quit anyway).
///
/// `free_shortcut` unregisters the global shortcut and runs before the lock is
/// released, so a relaunch can register it.
#[cfg(any(not(target_os = "macos"), test))]
fn begin_quit_wait(
    writer: &lightcal::local_events::Writer,
    kind: QuitKind,
    free_shortcut: impl FnOnce() -> Result<(), String>,
) {
    QUITTING.with(|quitting| quitting.set(true));
    if kind == QuitKind::User {
        if let Err(error) = free_shortcut() {
            eprintln!("Lightcal: could not free the global shortcut before quitting: {error}");
        }
        SINGLE_INSTANCE.with(|slot| *slot.borrow_mut() = None);
    }
    writer.retry_now();
}

/// Quits once every local event change is written. With a write in progress the window
/// hides at once and Lightcal waits at most 2 s, polling, so the UI thread never blocks
/// on the writer (ADR 0017). Once that wait has begun, a further quit leaves it and its
/// deadline alone.
#[cfg(any(not(target_os = "macos"), test))]
fn quit_after_writes(ui_weak: &slint::Weak<AppWindow>, kind: QuitKind) {
    if QUITTING.with(std::cell::Cell::get) {
        return;
    }
    close_thanks_prompt();
    let ctrl = active_controller();
    let writer = ctrl.as_ref().and_then(|c| c.borrow().local_writer.clone());
    let (Some(ctrl), Some(writer)) = (ctrl, writer.filter(|w| w.saving())) else {
        let _ = slint::quit_event_loop();
        return;
    };
    // The window goes first, before anything that can wait. Hiding it needs no
    // controller borrow, so Slint callbacks it triggers can still borrow the controller.
    if let Some(ui) = ui_weak.upgrade() {
        hide_application_window(&ui);
    }
    let mut c = ctrl.borrow_mut();
    #[cfg(windows)]
    if let Some(tray) = &c.tray_icon {
        let _ = tray.set_visible(false);
    }
    // Runs whatever the window's state. `bind` waits for the hotkey thread to
    // unregister the shortcut.
    let shortcut_mgr = &mut c.shortcut_mgr;
    begin_quit_wait(&writer, kind, || shortcut_mgr.bind(None).map(|_| ()));
    drop(c);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(50),
        move || {
            // A retry that failed again waits out its backoff: nothing more can happen
            // in the grace period, so Lightcal exits at once.
            if !writer.saving()
                || writer.last_write_failed()
                || std::time::Instant::now() >= deadline
            {
                let _ = slint::quit_event_loop();
            }
        },
    );
    QUIT_WAIT.with(|slot| *slot.borrow_mut() = Some(timer));
}

fn with_active_controller<F>(ui_weak: &slint::Weak<AppWindow>, f: F)
where
    F: FnOnce(&mut AppController, &AppWindow),
{
    if let (Some(ctrl), Some(ui)) = (active_controller(), ui_weak.upgrade()) {
        f(&mut ctrl.borrow_mut(), &ui);
    }
}

fn apply_loaded_provider(data: lightcal::calendars::CalendarLoad, ui_weak: slint::Weak<AppWindow>) {
    let snapshot = data.snapshot;
    with_active_controller(&ui_weak, |ctrl, ui| {
        if let Some(issue) = data.storage_issue {
            if matches!(
                issue,
                lightcal::calendars::StorageIssue::DecryptFailed { .. }
            ) {
                ctrl.decrypt_failures_in_process =
                    ctrl.decrypt_failures_in_process.saturating_add(1);
            }
            ctrl.storage_issue = Some(issue);
            ctrl.accounts.clear();
            ctrl.accounts_before_check = None;
            ctrl.ics_feed_errors.clear();
            ctrl.provider_loading = false;
            ctrl.set_remote_snapshot(snapshot);
            ctrl.sync_to_ui(ui);
            return;
        }
        ctrl.storage_issue = None;
        ctrl.decrypt_failures_in_process = 0;
        if !matches!(ctrl.storage_start_over, StorageStartOver::Done(_)) {
            ctrl.storage_start_over = StorageStartOver::Idle;
        }
        let previous = ctrl
            .accounts_before_check
            .take()
            .unwrap_or_else(|| std::mem::take(&mut ctrl.accounts));
        let mut next_accounts = Vec::with_capacity(data.accounts.len());
        let mut pruned_any = false;
        for loaded in data.accounts {
            let prev = previous
                .iter()
                .find(|p| p.provider == loaded.provider && p.key == loaded.key);
            let calendars_listed = loaded.calendars_listed;
            let mut entry = AccountEntry::from_loaded(loaded, prev);
            if entry.skipped > 0 {
                let skipped_note = if entry.provider == RefreshProvider::Google {
                    skipped_google_events(LocaleCode::En, entry.skipped)
                } else {
                    String::new()
                };
                if !skipped_note.is_empty() {
                    entry.error = if entry.error.is_empty() {
                        skipped_note
                    } else {
                        format!("{}; {skipped_note}", entry.error)
                    };
                }
            }
            // One-time prune after Keep on an ID-less legacy card (ADR 0018). It waits for a
            // received calendar list: Outlook can be Connected while that request failed.
            if entry.prune_missing_once
                && calendars_listed
                && matches!(
                    entry.state,
                    lightcal::calendars::account::AccountState::Connected { .. }
                )
            {
                let prefix = entry.calendar_prefix();
                let listed: std::collections::BTreeSet<&str> = snapshot
                    .sources
                    .iter()
                    .filter(|s| s.id.starts_with(&prefix))
                    .map(|s| s.id.as_str())
                    .collect();
                let before = ctrl.prefs.selected_calendar_ids.len();
                ctrl.prefs
                    .selected_calendar_ids
                    .retain(|id| !id.starts_with(&prefix) || listed.contains(id.as_str()));
                if ctrl.prefs.selected_calendar_ids.len() != before {
                    pruned_any = true;
                }
                entry.prune_missing_once = false;
            }
            next_accounts.push(entry);
        }
        if pruned_any {
            ctrl.persist();
        }
        ctrl.accounts = next_accounts;
        ctrl.ics_feed_errors = data.ics_feed_errors;
        ctrl.provider_loading = false;
        match &snapshot.status {
            lightcal::platform::ProviderStatus::AccessDenied => {
                ctrl.calendars_access_denied = true;
                ctrl.calendars_is_empty = snapshot.sources.is_empty();
            }
            lightcal::platform::ProviderStatus::NoCalendars => {
                ctrl.calendars_access_denied = false;
                ctrl.calendars_is_empty = true;
            }
            lightcal::platform::ProviderStatus::ProviderUnavailable(_) => {
                ctrl.calendars_access_denied = false;
                ctrl.calendars_is_empty = false;
            }
            _ => {
                ctrl.calendars_access_denied = false;
                ctrl.calendars_is_empty = snapshot.sources.is_empty();
            }
        }
        if matches!(
            snapshot.status,
            lightcal::platform::ProviderStatus::Available
                | lightcal::platform::ProviderStatus::NoCalendars
        ) {
            ctrl.last_refreshed = Some(chrono::Local::now());
        }
        ctrl.set_remote_snapshot(snapshot);
        ctrl.sync_to_ui(ui);
    });
}

fn request_update_check(ui_weak: slint::Weak<AppWindow>) {
    #[cfg(target_os = "macos")]
    {
        if lightcal::platform::macos::updates_available() {
            lightcal::platform::macos::check_updates();
            return;
        }
    }
    request_github_update_check(ui_weak);
}

// Sparkle owns macOS scheduling. Only explicit Check for Updates actions may
// reach its interactive checkForUpdates: entry point.
fn dispatch_automatic_update_check(enabled: bool, synthetic: bool, check: impl FnOnce()) {
    if enabled && !synthetic && !cfg!(target_os = "macos") {
        check();
    }
}

fn request_automatic_update_check(ui: slint::Weak<AppWindow>, enabled: bool, synthetic: bool) {
    dispatch_automatic_update_check(enabled, synthetic, || request_update_check(ui));
}

fn request_github_update_check(ui_weak: slint::Weak<AppWindow>) {
    if lightcal::installer::package_managed() {
        return;
    }
    let mut start = false;
    let mut failure_text = "";
    with_active_controller(&ui_weak, |ctrl, ui| {
        if ctrl.update_state != UpdateCheckState::Checking {
            ctrl.update_state = UpdateCheckState::Checking;
            failure_text = catalog(ctrl.prefs.locale()).worker_failed_error;
            ctrl.sync_to_ui(ui);
            start = true;
        }
    });
    if start {
        std::thread::spawn(move || {
            let state =
                run_guarded(|| lightcal::updater::check_latest_release(lightcal::version::VERSION))
                    .unwrap_or_else(|_| {
                        UpdateCheckState::InvalidResponse(failure_text.to_string())
                    });
            let _ = slint::invoke_from_event_loop(move || {
                with_active_controller(&ui_weak, |ctrl, ui| {
                    ctrl.update_state = state;
                    ctrl.sync_to_ui(ui);
                });
                let mut auto_install = false;
                with_active_controller(&ui_weak, |ctrl, _| {
                    auto_install = !cfg!(target_os = "macos")
                        && lightcal::installer::automatic_install_configured()
                        && ctrl.prefs.auto_install_updates
                        && matches!(ctrl.update_state, UpdateCheckState::UpdateAvailable { .. });
                });
                if auto_install {
                    request_install(ui_weak);
                }
            });
        });
    }
}

fn request_install(ui_weak: slint::Weak<AppWindow>) {
    #[cfg(target_os = "macos")]
    {
        let _ = ui_weak;
        if lightcal::platform::macos::updates_available() {
            lightcal::platform::macos::check_updates();
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        if lightcal::installer::package_managed() {
            return;
        }
        // Installing ends with Quit: with a failed save, ask first, before the installer
        // starts and waits on this process.
        let mut ask = false;
        with_active_controller(&ui_weak, |c, _| {
            ask = !c.install_busy && c.quit_needs_prompt()
        });
        if ask {
            let weak = ui_weak.clone();
            show_quit_prompt(&ui_weak, Rc::new(move || start_install(weak.clone())));
        } else {
            start_install(ui_weak);
        }
    }
}

/// Stages and launches the verified installer, then quits.
#[cfg(not(target_os = "macos"))]
fn start_install(ui_weak: slint::Weak<AppWindow>) {
    let mut directory = None;
    let mut failure_text = "";
    with_active_controller(&ui_weak, |ctrl, ui| {
        if !ctrl.install_busy {
            failure_text = catalog(ctrl.prefs.locale()).worker_failed_error;
            ctrl.install_busy = true;
            ctrl.install_status = "Downloading and verifying the signed update…".into();
            directory = Some(ctrl.store.dir().to_path_buf());
            ctrl.sync_to_ui(ui);
        }
    });
    let Some(directory) = directory else {
        return;
    };
    std::thread::spawn(move || {
        let result = run_guarded(|| {
            lightcal::installer::stage(&directory)
                .and_then(|path| lightcal::installer::launch_helper(&path))
        })
        .unwrap_or_else(|_| Err(failure_text.to_string()));
        let _ = slint::invoke_from_event_loop(move || match result {
            // The user already chose, before the installer started.
            Ok(()) => quit_after_writes(&ui_weak, QuitKind::Update),
            Err(error) => with_active_controller(&ui_weak, |ctrl, ui| {
                ctrl.install_busy = false;
                ctrl.install_status = if error.contains("LIGHTCAL_UPDATE_CERT_SHA256") {
                    catalog(ctrl.prefs.locale())
                        .manual_install_status
                        .to_string()
                } else {
                    error
                };
                ctrl.sync_to_ui(ui);
            }),
        });
    });
}

thread_local! {
    /// A calendar reload was requested while another load or account operation was running.
    static RELOAD_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether the last reload used the synthetic fixture (replayed reloads reuse it).
    static RELOAD_SYNTHETIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs a worker closure, converting a panic into an error so the completion callback
/// always runs and the busy flags it owns are always cleared.
fn run_guarded<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .map_err(|_| "worker panicked".to_string())
}

/// Runs a calendar load, converting a panic into an error message so the completion path
/// always runs and `provider_loading` is always cleared.
fn run_load_guarded<F>(load: F) -> Result<lightcal::calendars::CalendarLoad, String>
where
    F: FnOnce() -> lightcal::calendars::CalendarLoad,
{
    run_guarded(load)
        .map_err(|_| "Calendar refresh failed unexpectedly. It will be retried.".to_string())
}

/// Restores the account state saved before a check began. Only a still-`Checking` state is
/// replaced, so a state set by another operation is never overwritten.
fn restore_accounts_after_check(
    accounts: &mut [AccountEntry],
    before: &mut Option<Vec<AccountEntry>>,
) {
    if let Some(saved) = before.take() {
        for entry in saved {
            if let Some(current) = accounts
                .iter_mut()
                .find(|a| a.provider == entry.provider && a.key == entry.key)
            {
                if current.state == lightcal::calendars::account::AccountState::Checking {
                    *current = entry;
                }
            }
        }
    }
}

/// A load result is applied only while its request is still current and the displayed month
/// is the one that was loaded. Watchdog expiry does not change the request, so a healthy slow
/// result still qualifies.
fn result_is_visible(current_request: u64, request_id: u64, month_matches: bool) -> bool {
    current_request == request_id && month_matches
}

/// Applies watchdog expiry to the shared state. The request id is left alone so a late result
/// is still accepted. Returns true when the expiry applied.
fn expire_load(
    current_request: u64,
    request_id: u64,
    loading: &mut bool,
    accounts: &mut [AccountEntry],
    before: &mut Option<Vec<AccountEntry>>,
) -> bool {
    if !watchdog_should_expire(current_request, request_id, *loading) {
        return false;
    }
    *loading = false;
    restore_accounts_after_check(accounts, before);
    true
}

/// Returns true when a load may start now; otherwise records that one reload is pending.
fn start_or_defer_reload(busy: bool) -> bool {
    if busy {
        RELOAD_PENDING.with(|p| p.set(true));
        false
    } else {
        RELOAD_PENDING.with(|p| p.set(false));
        true
    }
}

fn take_pending_reload() -> bool {
    RELOAD_PENDING.with(|p| p.replace(false))
}

/// How long a calendar load may run before the UI stops waiting for it.
const LOAD_WATCHDOG_SECS: u64 = 90;

thread_local! {
    /// Watchdog for the in-flight load: (request id, timer). Dropping the timer stops it.
    static LOAD_WATCHDOG: std::cell::RefCell<Option<(u64, slint::Timer)>> =
        const { std::cell::RefCell::new(None) };
}

/// A watchdog fires only for the request that is still current and still loading.
fn watchdog_should_expire(current_request: u64, request_id: u64, loading: bool) -> bool {
    loading && current_request == request_id
}

/// A result that is not visible may release the in-flight guard only when it belongs to the
/// current request; a newer in-flight request owns the flag.
fn stale_result_releases_guard(current_request: u64, request_id: u64) -> bool {
    current_request == request_id
}

fn cancel_load_watchdog(request_id: u64) {
    LOAD_WATCHDOG.with(|w| {
        let mut slot = w.borrow_mut();
        if matches!(&*slot, Some((id, _)) if *id == request_id) {
            *slot = None;
        }
    });
}

fn start_load_watchdog(ui_weak: slint::Weak<AppWindow>, request_id: u64) {
    let timer = slint::Timer::default();
    let weak = ui_weak;
    timer.start(
        slint::TimerMode::SingleShot,
        std::time::Duration::from_secs(LOAD_WATCHDOG_SECS),
        move || {
            let mut expired = false;
            with_active_controller(&weak, |ctrl, ui| {
                if expire_load(
                    ctrl.provider_request,
                    request_id,
                    &mut ctrl.provider_loading,
                    &mut ctrl.accounts,
                    &mut ctrl.accounts_before_check,
                ) {
                    expired = true;
                    // The request stays alive: a late result for it is still applied.
                    ctrl.provider.status = lightcal::platform::ProviderStatus::ProviderUnavailable(
                        catalog(ctrl.prefs.locale()).refresh_slow_status.to_string(),
                    );
                    ctrl.sync_to_ui(ui);
                }
            });
            if expired {
                // Only replays when a reload is actually pending.
                replay_pending_reload(weak.clone());
            }
        },
    );
    LOAD_WATCHDOG.with(|w| *w.borrow_mut() = Some((request_id, timer)));
}

fn replay_pending_reload(ui_weak: slint::Weak<AppWindow>) {
    if take_pending_reload() {
        let synthetic = RELOAD_SYNTHETIC.with(|s| s.get());
        request_visible_calendars(ui_weak, synthetic);
    }
}

fn request_visible_calendars(ui_weak: slint::Weak<AppWindow>, use_synthetic: bool) {
    RELOAD_SYNTHETIC.with(|s| s.set(use_synthetic));
    let mut anchor = None;
    let mut request_id = 0;
    let mut config = None;
    with_active_controller(&ui_weak, |ctrl, ui| {
        if !start_or_defer_reload(ctrl.connection_busy || ctrl.provider_loading) {
            return;
        }
        ctrl.provider_request += 1;
        request_id = ctrl.provider_request;
        let month = ctrl.cal_state.displayed_month;
        anchor = LocalDate::new(month.year, month.month, 1);
        config = Some((ctrl.store.dir().to_path_buf(), ctrl.prefs.clone()));
        ctrl.provider_loading = true;
        if !ctrl.accounts.is_empty() && ctrl.accounts_before_check.is_none() {
            ctrl.accounts_before_check = Some(ctrl.accounts.clone());
            for acc in &mut ctrl.accounts {
                if !matches!(
                    acc.state,
                    lightcal::calendars::account::AccountState::Disconnected
                        | lightcal::calendars::account::AccountState::Connected { .. }
                        | lightcal::calendars::account::AccountState::Checking
                ) {
                    acc.state = lightcal::calendars::account::AccountState::Checking;
                }
            }
        }
        ctrl.sync_to_ui(ui);
    });
    if let (Some(anchor), Some((dir, prefs))) = (anchor, config) {
        start_load_watchdog(ui_weak.clone(), request_id);
        std::thread::spawn(move || {
            let result = run_load_guarded(|| {
                if use_synthetic {
                    lightcal::calendars::CalendarLoad {
                        snapshot: ProviderSnapshot::synthetic(anchor),
                        accounts: Vec::new(),
                        ics_feed_errors: Default::default(),
                        storage_issue: None,
                    }
                } else {
                    lightcal::calendars::query(
                        anchor,
                        &dir,
                        &prefs.microsoft_client_id,
                        &prefs.google_client_id,
                        &prefs.google_client_secret,
                        &prefs.selected_calendar_ids,
                        prefs.windows_calendars_enabled,
                        prefs.locale(),
                    )
                }
            });
            let _ = slint::invoke_from_event_loop(move || {
                cancel_load_watchdog(request_id);
                let mut still_visible = false;
                with_active_controller(&ui_weak, |ctrl, _| {
                    still_visible = result_is_visible(
                        ctrl.provider_request,
                        request_id,
                        ctrl.cal_state.displayed_month == anchor.year_month(),
                    );
                    if !still_visible
                        && stale_result_releases_guard(ctrl.provider_request, request_id)
                    {
                        ctrl.provider_loading = false;
                        restore_accounts_after_check(
                            &mut ctrl.accounts,
                            &mut ctrl.accounts_before_check,
                        );
                    }
                });
                match result {
                    Ok(data) if still_visible => apply_loaded_provider(data, ui_weak.clone()),
                    Ok(_) => {}
                    Err(_) if !still_visible => {}
                    Err(message) => with_active_controller(&ui_weak, |ctrl, ui| {
                        ctrl.provider_loading = false;
                        restore_accounts_after_check(
                            &mut ctrl.accounts,
                            &mut ctrl.accounts_before_check,
                        );
                        ctrl.provider.status =
                            lightcal::platform::ProviderStatus::ProviderUnavailable(message);
                        ctrl.sync_to_ui(ui);
                    }),
                }
                replay_pending_reload(ui_weak);
            });
        });
    }
}

enum CalendarAction {
    AddAccount {
        provider: RefreshProvider,
        client_id: String,
        client_secret: String,
    },
    ReconnectAccount {
        provider: RefreshProvider,
        key: String,
        client_id: String,
        client_secret: String,
    },
    ConfirmLegacyKeep(PendingLegacyConfirm),
    DisconnectAccount {
        provider: RefreshProvider,
        key: String,
    },
    AddIcs(String, String),
    RemoveIcs(String),
    StorageStartOver {
        allow_legacy_decrypt_rename: bool,
    },
}

enum ActionOutcome {
    #[allow(dead_code)]
    AddedNew {
        provider: RefreshProvider,
        key: String,
    },
    UpdatedExisting {
        provider: RefreshProvider,
        key: String,
    },
    #[allow(dead_code)]
    Reconnected {
        provider: RefreshProvider,
        key: String,
    },
    AlreadyOnOtherCard {
        provider: RefreshProvider,
        key: String,
    },
    DifferentAccount {
        provider: RefreshProvider,
        key: String,
    },
    IdentityFailed {
        provider: RefreshProvider,
        key: Option<String>,
        no_calendar: bool,
    },
    NeedsLegacyConfirm(PendingLegacyConfirm),
    LegacyKept {
        provider: RefreshProvider,
        key: String,
        account_id: String,
        label: Option<String>,
    },
    RemovedPrefix(String),
    AddedIcs,
    StartOverDone(Vec<String>),
    StartOverFailed(lightcal::secure_store::StoreError),
}

fn run_calendar_action(ui_weak: slint::Weak<AppWindow>, action: CalendarAction, synthetic: bool) {
    let is_oauth = matches!(
        action,
        CalendarAction::AddAccount { .. } | CalendarAction::ReconnectAccount { .. }
    );
    if is_oauth {
        forget_sign_in_url();
    }
    let mut config = None;
    with_active_controller(&ui_weak, |ctrl, ui| {
        let allowed = match &action {
            CalendarAction::StorageStartOver { .. } => true,
            _ if ctrl.storage_issue.is_some() => false,
            CalendarAction::DisconnectAccount { provider, key } => ctrl
                .accounts
                .iter()
                .any(|a| a.provider == *provider && a.key == *key && a.state.can_disconnect()),
            CalendarAction::RemoveIcs(id) => id.starts_with("ics:"),
            _ => true,
        };
        if !ctrl.connection_busy && !ctrl.provider_loading && allowed {
            let sign_in_epoch = if is_oauth {
                match SIGN_IN_GATE.begin() {
                    Ok(epoch) => epoch,
                    Err(error) => {
                        ctrl.connection_message = error.into();
                        ctrl.sync_to_ui(ui);
                        return;
                    }
                }
            } else {
                0
            };
            ctrl.connection_busy = true;
            ctrl.connection_message.clear();
            ctrl.connection_retryable = false;
            ctrl.provider_request += 1;
            config = Some((
                ctrl.store.dir().to_path_buf(),
                ctrl.cal_state.today,
                sign_in_epoch,
                ctrl.prefs.locale(),
            ));
            match &action {
                CalendarAction::AddAccount { provider, .. } => {
                    ctrl.active_sign_in = ActiveSignIn::Add(*provider);
                    ctrl.held_account = None;
                    ctrl.sign_in_cancelled = false;
                    ctrl.add_account_open = false;
                    ctrl.ics_dialog_open = false;
                }
                CalendarAction::ReconnectAccount { provider, key, .. } => {
                    ctrl.active_sign_in = ActiveSignIn::Reconnect {
                        provider: *provider,
                        key: key.clone(),
                    };
                    if let Some(entry) = ctrl
                        .accounts
                        .iter_mut()
                        .find(|a| a.provider == *provider && a.key == *key)
                    {
                        ctrl.held_account = Some(entry.clone());
                        entry.inline_notice = None;
                        entry.state = lightcal::calendars::account::AccountState::Connecting;
                    }
                    ctrl.sign_in_cancelled = false;
                    ctrl.add_account_open = false;
                    ctrl.ics_dialog_open = false;
                }
                CalendarAction::StorageStartOver { .. } => {
                    ctrl.storage_start_over = StorageStartOver::Running;
                }
                _ => {}
            }
            ctrl.sync_to_ui(ui);
        }
    });
    let Some((dir, anchor, sign_in_epoch, worker_locale)) = config else {
        return;
    };
    std::thread::spawn(move || {
        let operation = || -> Result<ActionOutcome, String> {
            if matches!(
                action,
                CalendarAction::AddAccount { .. }
                    | CalendarAction::ReconnectAccount { .. }
                    | CalendarAction::ConfirmLegacyKeep(_)
            ) {
                lightcal::secure_store::SecureStore::new(&dir).check_write_allowed()?;
            }
            if let CalendarAction::StorageStartOver {
                allow_legacy_decrypt_rename,
            } = &action
            {
                let _guard = lightcal::secure_store::credential_lock()?;
                let result = lightcal::secure_store::SecureStore::new(&dir)
                    .start_over(*allow_legacy_decrypt_rename);
                return Ok(match result {
                    Ok(outcome) => ActionOutcome::StartOverDone(outcome.set_aside_files),
                    Err(err) => ActionOutcome::StartOverFailed(err),
                });
            }
            // Browser OAuth and identity lookups run OUTSIDE the credential lock.
            type FetchedSignIn = (
                RefreshProvider,
                Option<String>,
                String,
                String,
                lightcal::calendars::account::AuthTokens,
                Result<
                    lightcal::calendars::account::AccountIdentity,
                    lightcal::calendars::account::IdentityError,
                >,
            );
            let mut fetched: Option<FetchedSignIn> = None;
            match &action {
                CalendarAction::AddAccount {
                    provider,
                    client_id,
                    client_secret,
                } => {
                    let tokens = match provider {
                        RefreshProvider::Microsoft => {
                            lightcal::calendars::microsoft::connect(client_id, |url| {
                                let _ = slint::invoke_from_event_loop(move || {
                                    remember_sign_in_url(&url);
                                    open_browser_link(&url);
                                });
                            })?
                        }
                        RefreshProvider::Google => {
                            lightcal::calendars::google::connect(client_id, client_secret, |url| {
                                let _ = slint::invoke_from_event_loop(move || {
                                    remember_sign_in_url(&url);
                                    open_browser_link(&url);
                                });
                            })?
                        }
                    };
                    if !SIGN_IN_GATE.is_current(sign_in_epoch) {
                        return Err("Sign-in cancelled".into());
                    }
                    let identity = match provider {
                        RefreshProvider::Microsoft => {
                            lightcal::calendars::microsoft::fetch_identity(&tokens.access_token)
                        }
                        RefreshProvider::Google => {
                            lightcal::calendars::google::fetch_identity(&tokens.access_token)
                        }
                    };
                    if !SIGN_IN_GATE.is_current(sign_in_epoch) {
                        return Err("Sign-in cancelled".into());
                    }
                    fetched = Some((
                        *provider,
                        None,
                        client_id.clone(),
                        client_secret.clone(),
                        tokens,
                        identity,
                    ));
                }
                CalendarAction::ReconnectAccount {
                    provider,
                    key,
                    client_id,
                    client_secret,
                } => {
                    let tokens = match provider {
                        RefreshProvider::Microsoft => {
                            lightcal::calendars::microsoft::connect(client_id, |url| {
                                let _ = slint::invoke_from_event_loop(move || {
                                    remember_sign_in_url(&url);
                                    open_browser_link(&url);
                                });
                            })?
                        }
                        RefreshProvider::Google => {
                            lightcal::calendars::google::connect(client_id, client_secret, |url| {
                                let _ = slint::invoke_from_event_loop(move || {
                                    remember_sign_in_url(&url);
                                    open_browser_link(&url);
                                });
                            })?
                        }
                    };
                    if !SIGN_IN_GATE.is_current(sign_in_epoch) {
                        return Err("Sign-in cancelled".into());
                    }
                    let identity = match provider {
                        RefreshProvider::Microsoft => {
                            lightcal::calendars::microsoft::fetch_identity(&tokens.access_token)
                        }
                        RefreshProvider::Google => {
                            lightcal::calendars::google::fetch_identity(&tokens.access_token)
                        }
                    };
                    if !SIGN_IN_GATE.is_current(sign_in_epoch) {
                        return Err("Sign-in cancelled".into());
                    }
                    fetched = Some((
                        *provider,
                        Some(key.clone()),
                        client_id.clone(),
                        client_secret.clone(),
                        tokens,
                        identity,
                    ));
                }
                CalendarAction::AddIcs(name, address) => {
                    let mut probe = {
                        let _guard = lightcal::secure_store::credential_lock()?;
                        lightcal::secure_store::SecureStore::new(&dir)
                            .load_accounts()
                            .map_err(String::from)?
                    };
                    let id = lightcal::calendars::add_feed(&mut probe, name, address)?;
                    let feed = probe
                        .ics
                        .iter()
                        .find(|f| f.id == id)
                        .ok_or("Could not prepare ICS subscription")?
                        .to_subscription();
                    lightcal::calendars::ics::fetch(&feed, anchor)?;
                }
                _ => {}
            }

            if let Some((provider, target_key, _, _, _, Err(identity_err))) = &fetched {
                let no_calendar = matches!(
                    identity_err,
                    lightcal::calendars::account::IdentityError::NoCalendarToRead
                );
                return Ok(ActionOutcome::IdentityFailed {
                    provider: *provider,
                    key: target_key.clone(),
                    no_calendar,
                });
            }

            let _guard = lightcal::secure_store::credential_lock()?;
            let save = || -> Result<ActionOutcome, String> {
                let store = lightcal::secure_store::SecureStore::new(&dir);
                let mut accounts = store.load_accounts().map_err(String::from)?;
                if let Some((
                    provider,
                    target_key,
                    client_id,
                    client_secret,
                    tokens,
                    Ok(identity),
                )) = fetched
                {
                    let secret_opt = (provider == RefreshProvider::Google
                        && !client_secret.is_empty())
                    .then_some(client_secret);
                    let client_opt = (!client_id.is_empty()).then_some(client_id);
                    if let Some(key) = target_key {
                        // Sign in again: check duplicate on OTHER card first (ADR 0018).
                        if let Some(other) = accounts
                            .find_by_account_id(provider, &identity.account_id)
                            .filter(|acc| acc.key != key)
                        {
                            let _ = other;
                            return Ok(ActionOutcome::AlreadyOnOtherCard { provider, key });
                        }
                        let Some(target) = accounts.find_by_key_mut(provider, &key) else {
                            return Err("Account was removed".into());
                        };
                        match target.account_id.clone() {
                            Some(existing_id) => {
                                if !lightcal::secure_store::account_ids_match(
                                    provider,
                                    &existing_id,
                                    &identity.account_id,
                                ) {
                                    return Ok(ActionOutcome::DifferentAccount { provider, key });
                                }
                                target.refresh_token = tokens.refresh_token;
                                target.client_id = client_opt;
                                target.client_secret = secret_opt;
                                if identity.label.is_some() {
                                    target.label = identity.label;
                                }
                                store.save_accounts(&accounts).map_err(String::from)?;
                                return Ok(ActionOutcome::Reconnected { provider, key });
                            }
                            None => {
                                // ID-less legacy card: ask Keep / Cancel before saving.
                                return Ok(ActionOutcome::NeedsLegacyConfirm(
                                    PendingLegacyConfirm {
                                        provider,
                                        key,
                                        refresh_token: tokens.refresh_token,
                                        client_id: client_opt,
                                        client_secret: secret_opt,
                                        account_id: identity.account_id,
                                        label: identity.label,
                                    },
                                ));
                            }
                        }
                    } else {
                        // Add an account: same account_id updates existing key.
                        if let Some(existing) =
                            accounts.accounts_mut(provider).iter_mut().find(|acc| {
                                acc.account_id.as_deref().is_some_and(|id| {
                                    lightcal::secure_store::account_ids_match(
                                        provider,
                                        id,
                                        &identity.account_id,
                                    )
                                })
                            })
                        {
                            let key = existing.key.clone();
                            existing.refresh_token = tokens.refresh_token;
                            existing.client_id = client_opt;
                            existing.client_secret = secret_opt;
                            if identity.label.is_some() {
                                existing.label = identity.label;
                            }
                            store.save_accounts(&accounts).map_err(String::from)?;
                            return Ok(ActionOutcome::UpdatedExisting { provider, key });
                        }
                        if accounts.accounts(provider).len()
                            >= lightcal::calendars::MAX_ACCOUNTS_PER_PROVIDER
                        {
                            return Err("Account limit reached".into());
                        }
                        let key = lightcal::secure_store::new_account_key(&accounts)?;
                        accounts.accounts_mut(provider).push(
                            lightcal::secure_store::StoredAccount {
                                key: key.clone(),
                                account_id: Some(identity.account_id),
                                label: identity.label,
                                refresh_token: tokens.refresh_token,
                                client_id: client_opt,
                                client_secret: secret_opt,
                                migrated_from_sha256: None,
                            },
                        );
                        store.save_accounts(&accounts).map_err(String::from)?;
                        return Ok(ActionOutcome::AddedNew { provider, key });
                    }
                }
                match &action {
                    CalendarAction::ConfirmLegacyKeep(pending) => {
                        if accounts
                            .find_by_account_id(pending.provider, &pending.account_id)
                            .is_some_and(|acc| acc.key != pending.key)
                        {
                            return Ok(ActionOutcome::AlreadyOnOtherCard {
                                provider: pending.provider,
                                key: pending.key.clone(),
                            });
                        }
                        let Some(target) = accounts.find_by_key_mut(pending.provider, &pending.key)
                        else {
                            return Err("Account was removed".into());
                        };
                        if let Some(existing_id) = target.account_id.as_deref() {
                            if !lightcal::secure_store::account_ids_match(
                                pending.provider,
                                existing_id,
                                &pending.account_id,
                            ) {
                                return Ok(ActionOutcome::DifferentAccount {
                                    provider: pending.provider,
                                    key: pending.key.clone(),
                                });
                            }
                        }
                        target.refresh_token = pending.refresh_token.clone();
                        target.client_id = pending.client_id.clone();
                        target.client_secret = pending.client_secret.clone();
                        target.account_id = Some(pending.account_id.clone());
                        target.label = pending.label.clone();
                        store.save_accounts(&accounts).map_err(String::from)?;
                        Ok(ActionOutcome::LegacyKept {
                            provider: pending.provider,
                            key: pending.key.clone(),
                            account_id: pending.account_id.clone(),
                            label: pending.label.clone(),
                        })
                    }
                    CalendarAction::DisconnectAccount { provider, key } => {
                        let migrated_hash = accounts
                            .find_by_key(*provider, key)
                            .and_then(|acc| acc.migrated_from_sha256.clone());
                        accounts
                            .accounts_mut(*provider)
                            .retain(|acc| acc.key != *key);
                        store.save_accounts(&accounts).map_err(String::from)?;
                        if let Some(hash) = migrated_hash {
                            let _ = store.clear_migrated_legacy_account(*provider, &hash);
                        }
                        Ok(ActionOutcome::RemovedPrefix(
                            provider.calendar_key_prefix(key),
                        ))
                    }
                    CalendarAction::AddIcs(name, address) => {
                        lightcal::calendars::add_feed(&mut accounts, name, address)?;
                        store.save_accounts(&accounts).map_err(String::from)?;
                        Ok(ActionOutcome::AddedIcs)
                    }
                    CalendarAction::RemoveIcs(id) => {
                        let migrated_hash = accounts
                            .ics
                            .iter()
                            .find(|f| f.id == *id)
                            .and_then(|f| f.migrated_from_sha256.clone());
                        accounts.ics.retain(|f| f.id != *id);
                        store.save_accounts(&accounts).map_err(String::from)?;
                        if let Some(hash) = migrated_hash {
                            let _ = store.clear_migrated_legacy_ics(id, &hash);
                        }
                        Ok(ActionOutcome::RemovedPrefix(id.clone()))
                    }
                    _ => Err("Invalid calendar action".into()),
                }
            };
            if sign_in_epoch != 0 {
                SIGN_IN_GATE.commit(sign_in_epoch, save)
            } else {
                save()
            }
        };
        let result = run_guarded(operation)
            .unwrap_or_else(|_| Err(catalog(worker_locale).worker_failed_error.to_string()));
        let _ =
            slint::invoke_from_event_loop(move || {
                if sign_in_epoch != 0 && !SIGN_IN_GATE.is_current(sign_in_epoch) {
                    return;
                }
                let mut should_reload = false;
                with_active_controller(&ui_weak, |ctrl, ui| {
                    ctrl.connection_busy = false;
                    forget_sign_in_url();
                    let held = ctrl.held_account.take();
                    let restore_held = |ctrl: &mut AppController| {
                        if let Some(prev) = held.clone() {
                            if let Some(slot) = ctrl
                                .accounts
                                .iter_mut()
                                .find(|a| a.provider == prev.provider && a.key == prev.key)
                            {
                                *slot = prev;
                            }
                        }
                    };
                    match result {
                        Ok(outcome) => match outcome {
                            ActionOutcome::AddedNew { .. } | ActionOutcome::Reconnected { .. } => {
                                ctrl.sign_in_cancelled = false;
                                should_reload = true;
                            }
                            ActionOutcome::UpdatedExisting { provider, key } => {
                                ctrl.sign_in_cancelled = false;
                                if let Some(acc) = ctrl
                                    .accounts
                                    .iter_mut()
                                    .find(|a| a.provider == provider && a.key == key)
                                {
                                    acc.inline_notice = Some(CardInlineNotice::DuplicateUpdated);
                                }
                                should_reload = true;
                            }
                            ActionOutcome::AlreadyOnOtherCard { provider, key } => {
                                restore_held(ctrl);
                                if let Some(acc) = ctrl
                                    .accounts
                                    .iter_mut()
                                    .find(|a| a.provider == provider && a.key == key)
                                {
                                    acc.inline_notice = Some(CardInlineNotice::AlreadyOnOtherCard);
                                }
                            }
                            ActionOutcome::DifferentAccount { provider, key } => {
                                restore_held(ctrl);
                                if let Some(acc) = ctrl
                                    .accounts
                                    .iter_mut()
                                    .find(|a| a.provider == provider && a.key == key)
                                {
                                    acc.inline_notice = Some(CardInlineNotice::DifferentAccount);
                                }
                            }
                            ActionOutcome::IdentityFailed {
                                provider,
                                key,
                                no_calendar,
                            } => {
                                restore_held(ctrl);
                                let notice = if no_calendar {
                                    CardInlineNotice::NoCalendarToRead
                                } else {
                                    CardInlineNotice::CalendarRequestFailed
                                };
                                if let Some(key) = key {
                                    if let Some(acc) = ctrl
                                        .accounts
                                        .iter_mut()
                                        .find(|a| a.provider == provider && a.key == key)
                                    {
                                        acc.inline_notice = Some(notice);
                                    }
                                } else {
                                    ctrl.connection_message = if no_calendar {
                                        lightcal::i18n::CalendarFailure::NoCalendarToRead
                                    } else {
                                        lightcal::i18n::CalendarFailure::CalendarRequestFailed
                                    }
                                    .into();
                                    ctrl.connection_retryable = true;
                                }
                            }
                            ActionOutcome::NeedsLegacyConfirm(pending) => {
                                restore_held(ctrl);
                                let address = pending
                                    .label
                                    .clone()
                                    .unwrap_or_else(|| pending.account_id.clone());
                                if let Some(acc) = ctrl.accounts.iter_mut().find(|a| {
                                    a.provider == pending.provider && a.key == pending.key
                                }) {
                                    acc.inline_notice =
                                        Some(CardInlineNotice::LegacyConfirm { address });
                                }
                                ctrl.set_pending_confirm(pending);
                            }
                            ActionOutcome::LegacyKept {
                                provider,
                                key,
                                account_id,
                                label,
                            } => {
                                ctrl.clear_pending_confirm(provider, &key);
                                if let Some(acc) = ctrl
                                    .accounts
                                    .iter_mut()
                                    .find(|a| a.provider == provider && a.key == key)
                                {
                                    acc.account_id = Some(account_id);
                                    acc.label = label;
                                    acc.inline_notice = None;
                                    acc.prune_missing_once = true;
                                }
                                should_reload = true;
                            }
                            ActionOutcome::RemovedPrefix(prefix) => {
                                if prefix.starts_with("ics:") {
                                    ctrl.ics_feed_errors.remove(&prefix);
                                } else if let Some((provider, key)) = parse_prefix_owner(&prefix) {
                                    ctrl.accounts
                                        .retain(|a| !(a.provider == provider && a.key == key));
                                    ctrl.clear_pending_confirm(provider, key);
                                }
                                ctrl.prefs
                                    .selected_calendar_ids
                                    .retain(|id| !id.starts_with(&prefix));
                                ctrl.persist();
                                should_reload = true;
                            }
                            ActionOutcome::AddedIcs => {
                                ui.set_ics_source_url("".into());
                                ui.set_ics_source_name("".into());
                                ctrl.ics_dialog_open = false;
                                should_reload = true;
                            }
                            ActionOutcome::StartOverDone(files) => {
                                ctrl.storage_issue = None;
                                ctrl.decrypt_failures_in_process = 0;
                                ctrl.accounts.clear();
                                ctrl.storage_start_over = StorageStartOver::Done(files);
                                should_reload = true;
                            }
                            ActionOutcome::StartOverFailed(err) => {
                                if matches!(
                                    err,
                                    lightcal::secure_store::StoreError::DecryptFailed { .. }
                                ) {
                                    ctrl.decrypt_failures_in_process =
                                        ctrl.decrypt_failures_in_process.saturating_add(1);
                                }
                                ctrl.storage_start_over = StorageStartOver::Failed(err.into());
                            }
                        },
                        Err(error) => {
                            restore_held(ctrl);
                            if matches!(ctrl.storage_start_over, StorageStartOver::Running) {
                                ctrl.storage_start_over = StorageStartOver::Failed(
                                    lightcal::calendars::StorageIssue::ReadFailed {
                                        legacy: false,
                                        message: error.clone(),
                                    },
                                );
                            } else {
                                ctrl.connection_message = error.into();
                            }
                        }
                    }
                    ctrl.sync_to_ui(ui);
                });
                if should_reload {
                    request_visible_calendars(ui_weak, synthetic);
                } else {
                    replay_pending_reload(ui_weak);
                }
            });
    });
}

#[derive(Debug, PartialEq, Eq)]
struct SnapshotCliArgs {
    out_dir: std::path::PathBuf,
    scale: u32,
    filter: Option<String>,
}

fn parse_snapshot_scale(raw: &str) -> Result<u32, String> {
    match raw.trim().parse::<u32>() {
        Ok(n @ 1..=4) => Ok(n),
        _ => Err("--scale requires an integer between 1 and 4.".into()),
    }
}

fn parse_snapshot_cli_args(args: &[String]) -> Result<Option<SnapshotCliArgs>, String> {
    if !args.iter().skip(1).any(|a| a == "--render-snapshots") {
        return Ok(None);
    }
    let mut out_dir = std::path::PathBuf::from("target/snapshots");
    let mut scale: u32 = 1;
    let mut filter: Option<String> = None;

    let mut i = 1;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--render-snapshots" {
            if let Some(next) = args.get(i + 1) {
                if !next.is_empty() && !next.starts_with('-') {
                    out_dir = std::path::PathBuf::from(next);
                    i += 1;
                }
            }
        } else if let Some(raw) = arg.strip_prefix("--scale=") {
            scale = parse_snapshot_scale(raw)?;
        } else if arg == "--scale" {
            let Some(next) = args.get(i + 1) else {
                return Err("--scale requires an integer between 1 and 4.".into());
            };
            scale = parse_snapshot_scale(next)?;
            i += 1;
        } else if let Some(raw) = arg.strip_prefix("--filter=") {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err("--filter requires a non-empty substring.".into());
            }
            filter = Some(trimmed.to_string());
        } else if arg == "--filter" {
            let Some(next) = args.get(i + 1) else {
                return Err("--filter requires a non-empty substring.".into());
            };
            let trimmed = next.trim();
            if trimmed.is_empty()
                || matches!(trimmed, "--render-snapshots" | "--scale" | "--filter")
                || trimmed.starts_with("--scale=")
                || trimmed.starts_with("--filter=")
            {
                return Err("--filter requires a non-empty substring.".into());
            }
            filter = Some(trimmed.to_string());
            i += 1;
        }
        i += 1;
    }

    Ok(Some(SnapshotCliArgs {
        out_dir,
        scale,
        filter,
    }))
}

fn parse_prefix_owner(prefix: &str) -> Option<(RefreshProvider, &str)> {
    if let Some(rest) = prefix.strip_prefix("graph:") {
        let key = rest.strip_suffix(':')?;
        return Some((RefreshProvider::Microsoft, key));
    }
    if let Some(rest) = prefix.strip_prefix("google:") {
        let key = rest.strip_suffix(':')?;
        return Some((RefreshProvider::Google, key));
    }
    None
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let native_smoke_requested = args.iter().any(|arg| arg == "--smoke-native");
    if native_smoke_requested {
        #[cfg(all(target_os = "macos", feature = "native-smoke"))]
        if let Err(error) = native_smoke::validate(&args) {
            eprintln!("{error}");
            std::process::exit(2);
        }
        #[cfg(not(all(target_os = "macos", feature = "native-smoke")))]
        {
            eprintln!("Native smoke checks require macOS and --features native-smoke.");
            std::process::exit(2);
        }
    }
    if args.get(1).map(String::as_str) == Some("--export-app-icon-png") {
        let path = args
            .get(2)
            .map(Path::new)
            .expect("Provide an output PNG path");
        let pixels = if cfg!(target_os = "macos") {
            lightcal::platform::windows::icon::render_macos_app_icon(1024)
        } else {
            lightcal::platform::windows::icon::render_app_icon(1024)
        };
        lightcal::snapshot::write_rgba_png(path, 1024, 1024, &pixels)
            .expect("Could not export application icon");
        return;
    }
    if args.get(1).map(String::as_str) == Some("--export-app-icon") {
        let path = args
            .get(2)
            .map(Path::new)
            .expect("Provide an output ICO path");
        std::fs::write(
            path,
            lightcal::platform::windows::icon::generate_application_ico(),
        )
        .expect("Could not write application icon");
        return;
    }
    if args.get(1).map(String::as_str) == Some("--export-icon-review") {
        let dir = args
            .get(2)
            .map(Path::new)
            .expect("Provide an output directory");
        let written = lightcal::platform::windows::icon::export_review_set(dir)
            .expect("Could not write icon review images");
        println!(
            "Wrote {} icon review images to {} (numerals: {})",
            written.len(),
            dir.display(),
            lightcal::platform::windows::icon::numeral_font_source()
        );
        return;
    }
    if args.get(1).map(String::as_str) == Some("--apply-update") {
        if let Some(path) = args.get(2).map(Path::new) {
            if let Err(error) = lightcal::installer::apply(path) {
                let _ = std::fs::write(path.with_extension("result.txt"), error);
                lightcal::installer::recover_after_failure(path);
                std::process::exit(1);
            }
        }
        return;
    }
    match parse_snapshot_cli_args(&args) {
        Ok(Some(opts)) => {
            lightcal::snapshot::set_snapshot_scale(opts.scale);
            lightcal::snapshot::set_snapshot_filter(opts.filter.as_deref());
            render_snapshots_to_dir(&opts.out_dir).expect("Failed to render UI snapshots");
            let rendered = lightcal::snapshot::snapshot_rendered_count();
            if let Some(pattern) = opts.filter.as_deref() {
                if rendered == 0 {
                    eprintln!("No snapshots matched --filter '{pattern}'.");
                    std::process::exit(1);
                }
                println!(
                    "Rendered {rendered} snapshot(s) matching '{pattern}' into {}",
                    opts.out_dir.display()
                );
            }
            return;
        }
        Ok(None) => {}
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(1);
        }
    }

    let instance_id = env::var_os("LIGHTCAL_DATA_DIR")
        .map(|path| {
            use std::hash::{Hash, Hasher};
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            path.hash(&mut hash);
            format!("Lightcal.Isolated.{:016x}", hash.finish())
        })
        .unwrap_or_else(|| "Lightcal".into());
    let _single_instance = match SingleInstance::acquire(&instance_id) {
        SingleInstance::FirstInstance(guard) => guard,
        SingleInstance::AlreadyRunning => {
            // Secondary launch signaled the primary instance and exits immediately.
            return;
        }
    };

    #[cfg(windows)]
    lightcal::platform::windows::taskbar::initialize_identity();

    let start_in_tray = args.iter().any(|a| a == "--tray" || a == "--background");
    let use_synthetic = args.iter().any(|a| a == "--synthetic-calendars");

    let store = PreferencesStore::from_env();
    let loaded = store.load();
    let loaded_warning = loaded.localized_warning();
    let mut prefs = loaded.preferences;
    if prefs.microsoft_client_id.is_empty() {
        prefs.microsoft_client_id = option_env!("LIGHTCAL_MICROSOFT_CLIENT_ID")
            .unwrap_or("")
            .to_string();
    }
    if prefs.google_client_id.is_empty() {
        prefs.google_client_id = option_env!("LIGHTCAL_GOOGLE_CLIENT_ID")
            .unwrap_or("")
            .to_string();
    }
    if prefs.google_client_secret.is_empty() {
        // A runtime value (environment or a local `.env`) overrides the embedded one.
        prefs.google_client_secret =
            lightcal::preferences::local_env_value("LIGHTCAL_GOOGLE_CLIENT_SECRET");
    }
    if prefs.google_client_secret.is_empty() {
        prefs.google_client_secret = option_env!("LIGHTCAL_GOOGLE_CLIENT_SECRET")
            .unwrap_or("")
            .to_string();
    }
    // Demo mode shows its sample calendars and sample local events without saving them
    // into the user's selection.
    let mut demo_shown = std::collections::BTreeSet::new();
    if use_synthetic {
        let mut forced = vec![lightcal::local_events::SOURCE_ID];
        if prefs.selected_calendar_ids.is_empty() {
            forced.extend(["win-work", "win-personal"]);
        }
        demo_shown.extend(
            forced
                .into_iter()
                .filter(|id| !prefs.selected_calendar_ids.contains(*id))
                .map(str::to_string),
        );
        prefs
            .selected_calendar_ids
            .extend(demo_shown.iter().cloned());
    } else if !cfg!(target_os = "macos") && !prefs.local_calendar_offered {
        // On this PC starts selected once, on a fresh install and on upgrade (ADR 0017).
        // The flag is saved with the next preference change; after that the selection
        // is the user's.
        prefs
            .selected_calendar_ids
            .insert(lightcal::local_events::SOURCE_ID.to_string());
        prefs.local_calendar_offered = true;
    }

    let today = current_local_date();
    let mut cal_state = CalendarState::new(today, prefs.first_weekday, prefs.gray_weekdays());
    cal_state.select_date(today);

    // Initial snapshot: synthetic fixture when requested, or immediate empty container while
    // background worker loads real WinRT calendars without blocking GUI startup.
    let provider = if use_synthetic {
        query_calendar_provider(today, true)
    } else {
        ProviderSnapshot {
            status: lightcal::platform::ProviderStatus::Available,
            sources: Vec::new(),
            occurrences: Vec::new(),
        }
    };

    let startup_mgr = StartupManager::from_env(store.dir());
    let mut shortcut_mgr = ShortcutManager::new();
    let mut startup_shortcut_error = String::new();
    let mut startup_conflicting_shortcut = None;
    if let Some(binding) = prefs.global_shortcut.as_deref() {
        if let Err(error) = shortcut_mgr.bind(Some(binding)) {
            startup_shortcut_error = error;
            startup_conflicting_shortcut = Some(binding.to_string());
        }
    }

    let ui = AppWindow::new().expect("Failed to create Lightcal window");
    apply_system_font(&ui, prefs.locale());
    #[cfg(target_os = "macos")]
    lightcal::platform::macos::watch(ui.window());
    #[cfg(not(target_os = "macos"))]
    lightcal::layout_shortcuts::install(ui.window());

    ACTIVE_UI.with(|u| {
        *u.borrow_mut() = Some(ui.as_weak());
    });

    let ui_weak_shortcut = ui.as_weak();
    shortcut_mgr.listen_for_trigger(move || {
        let ui_w = ui_weak_shortcut.clone();
        let _ = slint::invoke_from_event_loop(move || {
            with_active_controller(&ui_w, |c, w| {
                if !c.settings_open && application_window_is_open(w) {
                    hide_application_window(w);
                } else {
                    c.close_settings();
                    c.sync_to_ui(w);
                    show_application_window(w);
                    bring_to_foreground();
                }
            });
        });
    });
    #[cfg(windows)]
    let (
        tray_icon,
        tray_menu,
        open_item_id,
        today_item_id,
        settings_item_id,
        sponsor_item_id,
        quit_item_id,
    ) = {
        let now = chrono::Local::now();
        // Built like every later update (`AppController::sync_icons`), which then knows the
        // tray already shows these inputs.
        let icon_inputs = IconInputs::new(
            prefs.tray_icon_mode,
            prefs.tray_icon_monochrome,
            today.day,
            today.weekday(),
            (now.hour() as u8, now.minute() as u8),
            prefs.time_format,
            lightcal::platform::windows::icon::taskbar_prefers_dark_mode(resolve_dark_mode(
                prefs.theme,
            )),
        );
        let menu = muda::Menu::new();
        let labels = lightcal::i18n::tray_menu_copy(prefs.locale());
        let open_item = muda::MenuItem::new(labels.open, true, None);
        let today_item = muda::MenuItem::new(
            lightcal::i18n::catalog(prefs.locale()).today_button,
            true,
            None,
        );
        let settings_item = muda::MenuItem::new(labels.settings, true, None);
        let sponsor_item = muda::MenuItem::new(labels.sponsor, true, None);
        let quit_item = muda::MenuItem::new(labels.exit, true, None);
        let open_id = open_item.id().clone();
        let today_id = today_item.id().clone();
        let settings_id = settings_item.id().clone();
        let sponsor_id = sponsor_item.id().clone();
        let quit_id = quit_item.id().clone();
        let _ = menu.append(&open_item);
        let _ = menu.append(&today_item);
        let _ = menu.append(&settings_item);
        let _ = menu.append(&sponsor_item);
        let _ = menu.append(&muda::PredefinedMenuItem::separator());
        let _ = menu.append(&quit_item);
        let initial_tip = format!(
            "Lightcal · {}",
            format_date_line(prefs.locale(), today, true)
        );
        let tray = tray_icon_image(icon_inputs).and_then(|icon| {
            tray_icon::TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                // Left clicks toggle the calendar; only right clicks open this menu.
                .with_menu_on_left_click(false)
                .with_tooltip(&initial_tip)
                .with_icon(icon)
                .build()
                .ok()
        });
        if tray.is_some() {
            SYNCED_ICONS.with(|synced| synced.set(Some(icon_inputs)));
        }
        let items = TrayMenuItems {
            open: open_item.clone(),
            today: today_item.clone(),
            settings: settings_item.clone(),
            sponsor: sponsor_item.clone(),
            exit: quit_item.clone(),
            locale: std::cell::Cell::new(prefs.locale()),
        };
        (
            tray,
            items,
            open_id,
            today_id,
            settings_id,
            sponsor_id,
            quit_id,
        )
    };

    // Demo mode never opens the real file or takes the lock; its sample events are kept
    // in memory and discarded on exit.
    let local_dir = store.dir().to_path_buf();
    let (local, local_writer, local_cannot_save) = if cfg!(target_os = "macos") {
        (
            lightcal::local_events::LocalEvents::in_memory(Vec::new()),
            None,
            None,
        )
    } else if use_synthetic {
        (
            lightcal::local_events::LocalEvents::in_memory(lightcal::local_events::samples(today)),
            None,
            None,
        )
    } else {
        use lightcal::local_events::{LocalEvents, Storage, Writer};
        // Each write's outcome reaches the On this PC card (failed, retrying, saved).
        let report = |report: lightcal::local_events::WriteReport| {
            let _ = slint::invoke_from_event_loop(move || apply_local_write_report(report));
        };
        match Writer::spawn(Storage::new(&local_dir), report) {
            Ok(writer) => (LocalEvents::loading(), Some(writer), None),
            // Nothing could be saved without the writer: the events still load, read-only,
            // rather than accept changes that would be lost.
            Err(error) => {
                eprintln!("Lightcal: could not start the local events writer: {error}");
                (LocalEvents::loading(), None, Some(error.to_string()))
            }
        }
    };

    let ctrl = Rc::new(RefCell::new(AppController {
        store,
        prefs,
        cal_state,
        provider: provider.clone(),
        remote: provider,
        local,
        local_writer,
        editor: None,
        editor_panel: None,
        local_save_error: None,
        start_over: Default::default(),
        demo_shown,
        provider_request: 0,
        connection_busy: false,
        connection_message: Default::default(),
        connection_retryable: false,
        startup_warning: String::new(),
        accounts: Vec::new(),
        provider_loading: false,
        accounts_before_check: None,
        card_expanded: Default::default(),
        install_busy: false,
        install_status: String::new(),
        startup_mgr,
        shortcut_mgr,
        shortcut_error: startup_shortcut_error,
        startup_error: String::new(),
        conflicting_shortcut: startup_conflicting_shortcut,
        update_state: UpdateCheckState::Idle,
        settings_open: false,
        settings_tab: 0,
        #[cfg(windows)]
        tray_icon,
        #[cfg(windows)]
        tray_menu,
        calendars_access_denied: false,
        calendars_is_empty: false,
        add_account_open: false,
        ics_dialog_open: false,
        sign_in_cancelled: false,
        active_sign_in: ActiveSignIn::None,
        held_account: None,
        storage_issue: None,
        decrypt_failures_in_process: 0,
        storage_start_over: StorageStartOver::Idle,
        pending_legacy_confirms: Vec::new(),
        pending_legacy_add_choice: None,
        ics_feed_errors: Default::default(),
        thanks_store: (!use_synthetic).then(|| lightcal::thanks::ThanksStore::new(&local_dir)),
        agenda: Default::default(),
        last_refreshed: None,
        on_screen: popup_on_screen,
        animation_effects: lightcal::platform::animation_effects_enabled,
    }));
    if let Some(warning) = loaded_warning {
        ctrl.borrow_mut().startup_warning = warning;
    }

    ACTIVE_CONTROLLER.with(|c| {
        *c.borrow_mut() = Some(Rc::downgrade(&ctrl));
    });

    #[cfg(target_os = "macos")]
    {
        use lightcal::platform::macos;
        macos::initialize(mac_event);
        ui.on_select_mac_weekday(|mode| {
            let code = match mode {
                0 => macos::EVENT_WEEKDAY_OFF,
                1 => macos::EVENT_WEEKDAY_SHORT,
                _ => macos::EVENT_WEEKDAY_FULL,
            };
            mac_event_rust(code);
        });
        ui.on_toggle_mac_month(|| mac_event_rust(macos::EVENT_TOGGLE_MONTH));
        ui.on_connect_mac_calendars(|| mac_event_rust(macos::EVENT_REQUEST_ACCESS));
        ui.on_open_mac_calendar_app(|| mac_event_rust(macos::EVENT_OPEN_CALENDAR_APP));
        ui.on_start_window_drag(macos::start_window_drag);
        if env::var_os("LIGHTCAL_DATA_DIR").is_none() {
            ctrl.borrow_mut().prefs.start_with_windows = macos::startup_enabled();
        }
    }

    // Adds the local calendar to the first view.
    ctrl.borrow_mut().refresh_local_view();
    if !use_synthetic && !cfg!(target_os = "macos") {
        start_local_events_load(ui.as_weak(), local_dir, local_cannot_save);
    }
    ctrl.borrow().sync_to_ui(&ui);
    apply_window_chrome(&ui);

    // If starting in tray, hide the window initially; otherwise show it.
    if !start_in_tray {
        show_application_window(&ui);
    }

    // Load real WinRT calendar data off the UI thread so startup is never blocked
    if !use_synthetic {
        request_visible_calendars(ui.as_weak(), false);
    }

    // Opt-in Windows checks run at startup and daily; Sparkle schedules macOS checks.
    let auto_check = ctrl.borrow().prefs.auto_check_updates;
    request_automatic_update_check(ui.as_weak(), auto_check, use_synthetic);
    let update_timer = slint::Timer::default();
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        update_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(24 * 60 * 60),
            move || {
                let enabled = ctrl.borrow().prefs.auto_check_updates;
                request_automatic_update_check(ui_weak.clone(), enabled, use_synthetic);
            },
        );
    }
    let calendar_timer = slint::Timer::default();
    {
        let weak = ui.as_weak();
        calendar_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(15 * 60),
            move || request_visible_calendars(weak.clone(), use_synthetic),
        );
    }

    // Ensure post-show DPI scale factor and bottom-right taskbar anchoring are applied cleanly
    let startup_position_timer = slint::Timer::default();
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        let is_visible = !start_in_tray;
        startup_position_timer.start(
            slint::TimerMode::SingleShot,
            std::time::Duration::from_millis(25),
            move || {
                if is_visible {
                    if let Some(w) = ui_weak.upgrade() {
                        let c = ctrl.borrow();
                        if application_window_is_open(&w) {
                            sync_window_geometry(&w, c.settings_open);
                        }
                        #[cfg(windows)]
                        ensure_window_hooks(&w, lightcal::platform::windows::find_lightcal_hwnd());
                    }
                }
            },
        );
    }

    #[cfg(windows)]
    {
        // 1. Single-instance activation listener sleeping on Win32 kernel event (0.0% CPU)
        let ui_weak_act = ui.as_weak();
        let _ = _single_instance.listen_for_activation(move || {
            let ui_w = ui_weak_act.clone();
            let _ = slint::invoke_from_event_loop(move || {
                with_active_controller(&ui_w, |c, w| {
                    c.close_settings();
                    c.sync_to_ui(w);
                    show_application_window(w);
                    bring_to_foreground();
                });
            });
        });

        // Sign-out and shutdown: never delay the session, and give the local events
        // writer at most 1 s for its last attempt (ADR 0017).
        let session_end = lightcal::platform::windows::SessionEndWatch::new(|| {
            wait_for_writes_at_session_end(session_end_writer().as_ref());
        });
        SESSION_END.with(|slot| *slot.borrow_mut() = session_end);

        // 2. Event-driven system tray clicks (dispatches directly on mouse events, no busy polling)
        let ui_weak_tray = ui.as_weak();
        tray_icon::TrayIconEvent::set_event_handler(Some(move |ev| {
            if let tray_icon::TrayIconEvent::Click {
                button: tray_icon::MouseButton::Left,
                button_state: tray_icon::MouseButtonState::Up,
                ..
            } = ev
            {
                let ui_w = ui_weak_tray.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    with_active_controller(&ui_w, |c, w| {
                        if !c.settings_open && application_window_is_open(w) {
                            hide_application_window(w);
                        } else {
                            c.close_settings();
                            c.sync_to_ui(w);
                            show_application_window(w);
                            bring_to_foreground();
                        }
                    });
                });
            }
        }));

        // 3. Event-driven right-click tray context menu actions
        let ui_weak_menu = ui.as_weak();
        let open_id = open_item_id.clone();
        let today_id = today_item_id.clone();
        let settings_id = settings_item_id.clone();
        let sponsor_id = sponsor_item_id.clone();
        let quit_id = quit_item_id.clone();

        muda::MenuEvent::set_event_handler(Some(std::sync::Arc::new(
            move |ev: muda::MenuEvent| {
                let id = ev.id;
                let ui_w = ui_weak_menu.clone();
                let open_id = open_id.clone();
                let today_id = today_id.clone();
                let settings_id = settings_id.clone();
                let sponsor_id = sponsor_id.clone();
                let quit_id = quit_id.clone();

                let _ = slint::invoke_from_event_loop(move || {
                    if id == open_id {
                        with_active_controller(&ui_w, |c, w| {
                            c.sync_to_ui(w);
                            show_application_window(w);
                            bring_to_foreground();
                        });
                    } else if id == today_id {
                        with_active_controller(&ui_w, |c, w| {
                            c.cal_state.update_today(current_local_date());
                            c.cal_state.return_to_today();
                            c.close_settings();
                            c.sync_to_ui(w);
                            show_application_window(w);
                            bring_to_foreground();
                        });
                        request_visible_calendars(ui_w.clone(), use_synthetic);
                    } else if id == settings_id {
                        with_active_controller(&ui_w, |c, w| {
                            c.open_settings_tab(2); // App tab (language, startup, shortcut)
                            c.sync_to_ui(w);
                            show_application_window(w);
                            bring_to_foreground();
                        });
                    } else if id == sponsor_id {
                        // Opens only the allowlisted GitHub Sponsors page in the browser.
                        open_browser_link(lightcal::updater::SPONSOR_URL);
                    } else if id == quit_id {
                        request_quit(&ui_w);
                    }
                });
            },
        )));
    }

    #[cfg(target_os = "macos")]
    let _minute_timer = {
        let timer = Rc::new(slint::Timer::default());
        schedule_mac_minute_tick(&timer, ui.as_weak(), Rc::downgrade(&ctrl));
        timer
    };

    #[cfg(windows)]
    let mut last_today = today;
    #[cfg(windows)]
    let mut last_minute = chrono::Local::now().timestamp() / 60;

    // 4. Low-frequency 1-second timer for local midnight rollover and minute-based tray clock updates
    #[cfg(windows)]
    let clock_rollover_timer = slint::Timer::default();
    #[cfg(windows)]
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        clock_rollover_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(1000),
            move || {
                let now = chrono::Local::now();
                let now_date = current_local_date();
                let date_changed = now_date != last_today;
                let mut refresh_tray = false;

                if now_date != last_today {
                    last_today = now_date;
                    let mut c = ctrl.borrow_mut();
                    c.cal_state.update_today(now_date);
                    refresh_tray = true;
                }

                if now.timestamp() / 60 != last_minute {
                    last_minute = now.timestamp() / 60;
                    // Display changes reach the hooked window while it is on screen, but
                    // not reliably while it is hidden in the tray (or never shown yet), so
                    // the icon size is asked again each minute until it is visible.
                    let reported = WINDOW_HOOKS.with(|slot| slot.borrow().is_attached())
                        && lightcal::platform::windows::main_window_is_open() == Some(true);
                    if !reported {
                        lightcal::platform::windows::icon::forget_small_icon_size();
                    }
                    refresh_tray = true;
                }

                if refresh_tray {
                    if let Some(w) = ui_weak.upgrade() {
                        let c = ctrl.borrow();
                        if date_changed || (c.on_screen)() || w.window().is_visible() {
                            c.sync_to_ui(&w);
                        } else {
                            c.sync_icons(now);
                        }
                    }
                }
                if date_changed {
                    request_visible_calendars(ui_weak.clone(), use_synthetic);
                }
            },
        );
    }

    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_prev_month(move || {
            let mut c = ctrl.borrow_mut();
            c.cal_state.prev_month();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
            drop(c);
            request_visible_calendars(ui_weak.clone(), use_synthetic);
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_next_month(move || {
            let mut c = ctrl.borrow_mut();
            c.cal_state.next_month();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
            drop(c);
            request_visible_calendars(ui_weak.clone(), use_synthetic);
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_return_to_today(move || {
            let mut c = ctrl.borrow_mut();
            c.cal_state.update_today(current_local_date());
            c.cal_state.return_to_today();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
            drop(c);
            request_visible_calendars(ui_weak.clone(), use_synthetic);
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_select_cell(move |idx| {
            let mut c = ctrl.borrow_mut();
            let previous_month = c.cal_state.displayed_month;
            if let Some(date) = c.cal_state.date_at_cell(idx as usize) {
                c.cal_state.select_date(date);
            }
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
            let changed_month = previous_month != c.cal_state.displayed_month;
            drop(c);
            if changed_month {
                request_visible_calendars(ui_weak.clone(), use_synthetic);
            }
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_move_selection_by(move |delta| {
            if let Some(w) = ui_weak.upgrade() {
                hover_follow::hide_hover_for_keys(&w);
            }
            let mut c = ctrl.borrow_mut();
            let previous_month = c.cal_state.displayed_month;
            c.cal_state.move_selection_by_days(delta);
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
            let changed_month = previous_month != c.cal_state.displayed_month;
            drop(c);
            if changed_month {
                request_visible_calendars(ui_weak.clone(), use_synthetic);
            }
        });
    }
    local_editor::connect_local_card_callbacks(&ui, &ctrl);
    local_editor::connect_local_editor_callbacks(&ui, &ctrl, move |weak| {
        request_visible_calendars(weak, use_synthetic)
    });
    calendar_view::connect_agenda_callbacks(&ui, &ctrl, move |weak| {
        request_visible_calendars(weak, use_synthetic)
    });

    wire_settings_navigation(&ui, &ctrl, sync_window_geometry);
    wire_language(&ui, &ctrl);
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_select_theme(move |mode| {
            let mut c = ctrl.borrow_mut();
            c.prefs.theme = ThemePreference::from_str_lossy(mode.as_str());
            c.persist();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_select_tray_icon_mode(move |mode| {
            let mut c = ctrl.borrow_mut();
            c.prefs.tray_icon_mode = TrayIconMode::from_str_lossy(mode.as_str());
            c.persist();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_toggle_tray_icon_monochrome(move || {
            let mut c = ctrl.borrow_mut();
            c.prefs.tray_icon_monochrome = !c.prefs.tray_icon_monochrome;
            c.persist();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_toggle_gray_weekday(move |idx| {
            let mut c = ctrl.borrow_mut();
            let day = Weekday::from_monday_index(idx as u8);
            let mut set = c.prefs.gray_weekdays();
            set.toggle(day);
            c.prefs.set_gray_weekdays(set);
            c.cal_state.gray_weekdays = set;
            c.persist();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_toggle_show_week_numbers(move || {
            let mut c = ctrl.borrow_mut();
            c.prefs.show_week_numbers = !c.prefs.show_week_numbers;
            c.persist();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_toggle_show_weekday(move || {
            let mut c = ctrl.borrow_mut();
            c.prefs.show_weekday = !c.prefs.show_weekday;
            c.persist();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
        });
    }
    wire_startup_setting(&ui, &ctrl, StartupManager::set_enabled);

    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_record_shortcut(move |text, control, alt, shift, meta| {
            let mut c = ctrl.borrow_mut();
            #[cfg(windows)]
            let pressed = pressed_main_key();
            #[cfg(target_os = "macos")]
            let pressed = lightcal::platform::macos::current_key_name().map(str::to_string);
            #[cfg(not(any(windows, target_os = "macos")))]
            let pressed: Option<String> = None;
            if let Some(candidate) =
                shortcut_from_press(pressed.as_deref(), text.as_str(), control, alt, shift, meta)
            {
                apply_shortcut(&mut c, &candidate);
            }
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
        });
    }
    {
        ui.on_reopen_sign_in_browser(move || {
            if let Some(url) = LAST_SIGN_IN_URL.with(|slot| slot.borrow().clone()) {
                open_browser_link(&url);
            }
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_clear_shortcut(move || {
            let mut c = ctrl.borrow_mut();
            let _ = c.shortcut_mgr.bind(None);
            c.prefs.global_shortcut = None;
            c.shortcut_error.clear();
            c.conflicting_shortcut = None;
            c.persist();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_toggle_calendar_source(move |id| {
            let mut c = ctrl.borrow_mut();
            let local = id.as_str() == lightcal::local_events::SOURCE_ID;
            c.toggle_calendar(id.to_string());
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
            drop(c);
            // Local events never come from a provider, so only the view changes.
            if !local {
                request_visible_calendars(ui_weak.clone(), use_synthetic);
            }
        });
    }
    wire_outlook_sign_in(&ui, &ctrl, use_synthetic);

    {
        let ctrl = Rc::clone(&ctrl);
        let weak = ui.as_weak();
        ui.on_disconnect_microsoft(move || {
            let key = ctrl
                .borrow()
                .accounts
                .iter()
                .find(|a| a.provider == RefreshProvider::Microsoft)
                .map(|a| a.key.clone());
            if let Some(key) = key {
                run_calendar_action(
                    weak.clone(),
                    CalendarAction::DisconnectAccount {
                        provider: RefreshProvider::Microsoft,
                        key,
                    },
                    use_synthetic,
                );
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_add_ics_source(move |name, address| {
            run_calendar_action(
                weak.clone(),
                CalendarAction::AddIcs(
                    if name.trim().is_empty() {
                        ics_name_from_address(address.as_str())
                    } else {
                        name.to_string()
                    },
                    address.to_string(),
                ),
                use_synthetic,
            )
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_remove_calendar_source(move |id| {
            let mut native = false;
            with_active_controller(&weak, |c, w| {
                native = c.disconnect_native_source(id.as_str());
                if native {
                    c.sync_to_ui(w);
                }
            });
            if native {
                request_visible_calendars(weak.clone(), use_synthetic);
                return;
            }
            run_calendar_action(
                weak.clone(),
                CalendarAction::RemoveIcs(id.to_string()),
                use_synthetic,
            )
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let weak = ui.as_weak();
        ui.on_toggle_legacy_windows(move || {
            {
                let mut c = ctrl.borrow_mut();
                c.prefs.windows_calendars_enabled = !c.prefs.windows_calendars_enabled;
                c.persist();
                if let Some(w) = weak.upgrade() {
                    c.sync_to_ui(&w);
                }
            }
            request_visible_calendars(weak.clone(), use_synthetic);
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_refresh_calendars(move || {
            request_visible_calendars(ui_weak.clone(), use_synthetic);
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_install_update(move || {
            if lightcal::installer::automatic_install_configured() {
                request_install(weak.clone());
                return;
            }
            let url = ctrl_release_url(&weak);
            open_browser_link(&url);
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let weak = ui.as_weak();
        ui.on_toggle_auto_install_updates(move || {
            let mut c = ctrl.borrow_mut();
            let desired = !c.prefs.auto_install_updates;
            if desired && !lightcal::installer::automatic_install_configured() {
                c.install_status = catalog(c.prefs.locale()).manual_install_status.to_string();
                if let Some(w) = weak.upgrade() {
                    c.sync_to_ui(&w);
                }
                return;
            }
            c.prefs.auto_install_updates = desired;
            if desired {
                c.prefs.auto_check_updates = true;
            }
            c.persist();
            if let Some(w) = weak.upgrade() {
                c.sync_to_ui(&w);
            }
            drop(c);
            request_automatic_update_check(weak.clone(), desired, use_synthetic);
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_check_updates(move || {
            let c = ctrl.borrow();
            if let UpdateCheckState::UpdateAvailable { release_url, .. } = &c.update_state {
                open_browser_link(release_url);
                return;
            }
            drop(c);
            request_update_check(ui_weak.clone());
        });
    }
    {
        ui.on_open_external_url(move |url| {
            open_browser_link(url.as_str());
        });
        ui.on_open_sponsor(|one_time| {
            open_browser_link(if one_time {
                lightcal::updater::SPONSOR_ONCE_URL
            } else {
                lightcal::updater::SPONSOR_URL
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_dismiss_compact(move || {
            if let Some(w) = ui_weak.upgrade() {
                hide_application_window(&w);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.window().on_close_requested(move || {
            if let Some(w) = ui_weak.upgrade() {
                hide_application_window(&w);
            }
            slint::CloseRequestResponse::KeepWindowShown
        });
    }

    wire_first_weekday(&ui, &ctrl);
    wire_time_format(&ui, &ctrl);

    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_toggle_highlight_current_month(move || {
            let mut c = ctrl.borrow_mut();
            c.prefs.highlight_current_month = !c.prefs.highlight_current_month;
            c.persist();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_toggle_show_event_dots(move || {
            let mut c = ctrl.borrow_mut();
            c.prefs.show_event_dots = !c.prefs.show_event_dots;
            c.persist();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
        });
    }
    wire_decoration(&ui, &ctrl);
    hover_follow::wire_hover_follow(&ui);
    wire_date_size(&ui, &ctrl, sync_window_geometry);
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_toggle_auto_check_updates(move || {
            let mut c = ctrl.borrow_mut();
            c.prefs.auto_check_updates = !c.prefs.auto_check_updates;
            c.persist();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
            let enabled = c.prefs.auto_check_updates;
            drop(c);
            request_automatic_update_check(ui_weak.clone(), enabled, use_synthetic);
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let ui_weak = ui.as_weak();
        ui.on_reset_shortcut(move || {
            let mut c = ctrl.borrow_mut();
            let _ = c.shortcut_mgr.bind(None);
            c.prefs.global_shortcut = None;
            c.shortcut_error.clear();
            c.conflicting_shortcut = None;
            c.persist();
            if let Some(w) = ui_weak.upgrade() {
                c.sync_to_ui(&w);
            }
        });
    }
    {
        ui.on_open_privacy_settings(move || {
            #[cfg(target_os = "macos")]
            lightcal::platform::macos::open_url(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars",
            );
            #[cfg(not(target_os = "macos"))]
            open_browser_link("ms-settings:privacy-calendar");
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_dismiss_startup_warning(move || {
            with_active_controller(&ui_weak, |ctrl, ui| {
                ctrl.startup_warning.clear();
                ctrl.sync_to_ui(ui);
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_retry_calendar_sync(move || {
            request_visible_calendars(ui_weak.clone(), use_synthetic);
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_add_calendar_account(move || {
            with_active_controller(&weak, |c, w| {
                c.add_account_open = true;
                c.ics_dialog_open = false;
                c.pending_legacy_add_choice = None;
                c.sync_to_ui(w);
            });
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_close_account_dialogs(move || {
            with_active_controller(&weak, |c, w| {
                if c.ics_dialog_open && c.connection_busy {
                    return;
                }
                c.add_account_open = false;
                c.ics_dialog_open = false;
                c.pending_legacy_add_choice = None;
                c.sync_to_ui(w);
                w.invoke_focus_calendar_keys();
            });
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_choose_outlook_account(move || {
            if let Some(w) = weak.upgrade() {
                w.invoke_connect_microsoft();
            }
        });
    }
    wire_google_sign_in(&ui, &ctrl, use_synthetic);

    {
        let ctrl = Rc::clone(&ctrl);
        let weak = ui.as_weak();
        ui.on_disconnect_google(move || {
            let key = ctrl
                .borrow()
                .accounts
                .iter()
                .find(|a| a.provider == RefreshProvider::Google)
                .map(|a| a.key.clone());
            if let Some(key) = key {
                run_calendar_action(
                    weak.clone(),
                    CalendarAction::DisconnectAccount {
                        provider: RefreshProvider::Google,
                        key,
                    },
                    use_synthetic,
                );
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_toggle_account_card(move |card_id| {
            with_active_controller(&weak, |c, w| {
                let total = c.total_account_cards();
                let currently_collapsed =
                    resolve_card_collapsed(card_id.as_str(), total, &c.card_expanded);
                c.card_expanded
                    .insert(card_id.to_string(), currently_collapsed);
                c.sync_to_ui(w);
            });
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let weak = ui.as_weak();
        ui.on_account_card_action(move |card_id| {
            if card_id == "windows" {
                if let Some(w) = weak.upgrade() {
                    w.invoke_open_privacy_settings();
                }
                return;
            }
            let Some((provider, key)) = parse_account_card_id(card_id.as_str()) else {
                return;
            };
            let key = key.to_string();
            let action = {
                let mut c = ctrl.borrow_mut();
                let pending_legacy = c.pending_confirm(provider, &key).cloned();
                let Some(acc) = c
                    .accounts
                    .iter_mut()
                    .find(|a| a.provider == provider && a.key == key)
                else {
                    return;
                };
                match acc.inline_notice.clone() {
                    Some(CardInlineNotice::DuplicateUpdated) => {
                        acc.inline_notice = None;
                        if let Some(w) = weak.upgrade() {
                            c.sync_to_ui(&w);
                        }
                        return;
                    }
                    Some(CardInlineNotice::LegacyConfirm { .. }) => {
                        if let Some(pending) = pending_legacy {
                            Some(CalendarAction::ConfirmLegacyKeep(pending))
                        } else {
                            acc.inline_notice = None;
                            if let Some(w) = weak.upgrade() {
                                c.sync_to_ui(&w);
                            }
                            return;
                        }
                    }
                    _ => None,
                }
            };
            if let Some(action) = action {
                run_calendar_action(weak.clone(), action, use_synthetic);
                return;
            }
            start_provider_reconnect(&weak, &ctrl, provider, key, use_synthetic);
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_account_card_secondary_action(move |card_id| {
            let Some((provider, key)) = parse_account_card_id(card_id.as_str()) else {
                return;
            };
            let key = key.to_string();
            with_active_controller(&weak, |c, w| {
                if let Some(acc) = c
                    .accounts
                    .iter_mut()
                    .find(|a| a.provider == provider && a.key == key)
                {
                    if matches!(
                        acc.inline_notice,
                        Some(CardInlineNotice::LegacyConfirm { .. })
                    ) {
                        acc.inline_notice = None;
                        c.clear_pending_confirm(provider, &key);
                    }
                }
                c.sync_to_ui(w);
            });
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let weak = ui.as_weak();
        ui.on_reconnect_account(move |card_id| {
            let Some((provider, key)) = parse_account_card_id(card_id.as_str()) else {
                return;
            };
            start_provider_reconnect(&weak, &ctrl, provider, key.to_string(), use_synthetic);
        });
    }
    wire_account_card_sources(&ui, use_synthetic);
    {
        let ctrl = Rc::clone(&ctrl);
        let weak = ui.as_weak();
        ui.on_legacy_add_reconnect(move || {
            let target = {
                let mut c = ctrl.borrow_mut();
                let provider = c.pending_legacy_add_choice.take();
                provider.and_then(|p| {
                    c.accounts
                        .iter()
                        .find(|a| a.provider == p && a.is_expired_without_id())
                        .map(|a| (p, a.key.clone()))
                })
            };
            if let Some((provider, key)) = target {
                start_provider_reconnect(&weak, &ctrl, provider, key, use_synthetic);
            }
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let weak = ui.as_weak();
        ui.on_legacy_add_another(move || {
            let provider = ctrl.borrow_mut().pending_legacy_add_choice.take();
            if let Some(provider) = provider {
                start_provider_add(&weak, &ctrl, provider, use_synthetic, true);
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_legacy_add_cancel(move || {
            with_active_controller(&weak, |c, w| {
                c.pending_legacy_add_choice = None;
                c.sync_to_ui(w);
            });
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_storage_try_now(move || {
            with_active_controller(&weak, |c, w| {
                if matches!(c.storage_start_over, StorageStartOver::Failed(_)) {
                    c.storage_start_over = StorageStartOver::Idle;
                    c.sync_to_ui(w);
                }
            });
            request_visible_calendars(weak.clone(), use_synthetic);
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_storage_ask_start_over(move || {
            with_active_controller(&weak, |c, w| {
                c.storage_start_over = StorageStartOver::Asking;
                c.sync_to_ui(w);
            });
        });
    }
    {
        let weak = ui.as_weak();
        let ctrl = Rc::clone(&ctrl);
        ui.on_storage_start_over(move || {
            let allow_legacy_decrypt_rename = ctrl.borrow().decrypt_failures_in_process >= 2;
            run_calendar_action(
                weak.clone(),
                CalendarAction::StorageStartOver {
                    allow_legacy_decrypt_rename,
                },
                use_synthetic,
            );
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_storage_cancel_start_over(move || {
            with_active_controller(&weak, |c, w| {
                c.storage_start_over = StorageStartOver::Idle;
                c.sync_to_ui(w);
            });
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        ui.on_storage_show_folder(move || {
            #[cfg(windows)]
            {
                let c = ctrl.borrow();
                if let StorageStartOver::Done(files) = &c.storage_start_over {
                    if let Some(first) = files.first() {
                        lightcal::platform::windows::reveal_in_explorer(&c.store.dir().join(first));
                        return;
                    }
                }
                lightcal::platform::windows::reveal_in_explorer(c.store.dir());
            }
            #[cfg(not(windows))]
            let _ = &ctrl;
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_storage_ok(move || {
            with_active_controller(&weak, |c, w| {
                c.storage_start_over = StorageStartOver::Idle;
                c.sync_to_ui(w);
            });
        });
    }
    {
        let ctrl = Rc::clone(&ctrl);
        let weak = ui.as_weak();
        ui.on_retry_sign_in(move || {
            let active = ctrl.borrow().active_sign_in.clone();
            match active {
                ActiveSignIn::Add(provider) => {
                    start_provider_add(&weak, &ctrl, provider, use_synthetic, true);
                }
                ActiveSignIn::Reconnect { provider, key } => {
                    start_provider_reconnect(&weak, &ctrl, provider, key, use_synthetic);
                }
                ActiveSignIn::None => {
                    start_provider_add(
                        &weak,
                        &ctrl,
                        RefreshProvider::Microsoft,
                        use_synthetic,
                        false,
                    );
                }
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_choose_ics_account(move || {
            with_active_controller(&weak, |c, w| {
                c.add_account_open = false;
                c.ics_dialog_open = true;
                c.connection_message.clear();
                c.sync_to_ui(w);
            });
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_cancel_account_sign_in(move || {
            match SIGN_IN_GATE.cancel() {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    with_active_controller(&weak, |c, w| {
                        c.connection_message = error.into();
                        c.sync_to_ui(w);
                    });
                    return;
                }
            }
            with_active_controller(&weak, |c, w| {
                c.connection_busy = false;
                c.sign_in_cancelled = true;
                forget_sign_in_url();
                if let Some(prev) = c.held_account.take() {
                    if let Some(slot) = c
                        .accounts
                        .iter_mut()
                        .find(|a| a.provider == prev.provider && a.key == prev.key)
                    {
                        *slot = prev;
                    }
                }
                c.connection_message.clear();
                c.sync_to_ui(w);
            });
            replay_pending_reload(weak.clone());
        });
    }

    SINGLE_INSTANCE.with(|slot| *slot.borrow_mut() = Some(_single_instance));
    #[cfg(all(target_os = "macos", feature = "native-smoke"))]
    let smoke = native_smoke_requested.then(|| native_smoke::start(&ui));
    slint::run_event_loop_until_quit().expect("Failed to run Slint event loop");
    SINGLE_INSTANCE.with(|slot| *slot.borrow_mut() = None);
    #[cfg(all(target_os = "macos", feature = "native-smoke"))]
    if smoke.is_some_and(|smoke| !smoke.passed()) {
        std::process::exit(1);
    }
}

#[cfg(target_os = "macos")]
extern "C" fn mac_event(event: i32) {
    mac_event_rust(event);
}

#[cfg(target_os = "macos")]
fn mac_event_rust(event: i32) {
    use lightcal::platform::macos;
    let _ = slint::invoke_from_event_loop(move || {
        ACTIVE_UI.with(|slot| {
            let Some(weak) = slot.borrow().clone() else {
                return;
            };
            if event == macos::EVENT_REQUEST_ACCESS {
                with_active_controller(&weak, |c, w| {
                    c.add_account_open = false;
                    c.prefs.windows_calendars_enabled = true;
                    c.persist();
                    c.sync_to_ui(w);
                });
                macos::request_access();
            } else if event == macos::EVENT_OPEN_CALENDAR_APP {
                macos::open_calendar();
            } else if event == macos::EVENT_CHECK_UPDATES {
                request_update_check(weak);
            } else if event == macos::EVENT_QUIT {
                close_thanks_prompt();
                let _ = slint::quit_event_loop();
            } else {
                with_active_controller(&weak, |c, w| match event {
                    macos::EVENT_TOGGLE if application_window_is_open(w) && !c.settings_open => {
                        hide_application_window(w)
                    }
                    macos::EVENT_TOGGLE | macos::EVENT_OPEN => {
                        c.close_settings();
                        c.sync_to_ui(w);
                        show_application_window(w);
                    }
                    macos::EVENT_OPEN_SETTINGS => {
                        c.open_settings_tab(2);
                        c.sync_to_ui(w);
                        show_application_window(w);
                    }
                    macos::EVENT_OPEN_ACCOUNTS => {
                        c.open_settings_tab(1);
                        c.sync_to_ui(w);
                        show_application_window(w);
                    }
                    macos::EVENT_DOCK_REOPEN => {
                        // Dock activation restores the current view; it never toggles it off.
                        c.sync_to_ui(w);
                        show_application_window(w);
                    }
                    macos::EVENT_DISMISS if !c.settings_open => hide_application_window(w),
                    macos::EVENT_WEEKDAY_OFF..=macos::EVENT_WEEKDAY_FULL => {
                        c.prefs.mac_weekday = match event {
                            macos::EVENT_WEEKDAY_OFF => lightcal::preferences::MenuWeekday::Off,
                            macos::EVENT_WEEKDAY_SHORT => lightcal::preferences::MenuWeekday::Short,
                            _ => lightcal::preferences::MenuWeekday::Full,
                        };
                        c.persist();
                        c.sync_to_ui(w);
                    }
                    macos::EVENT_TOGGLE_MONTH => {
                        c.prefs.mac_show_month = !c.prefs.mac_show_month;
                        c.persist();
                        c.sync_to_ui(w);
                    }
                    macos::EVENT_VIEW_CHANGED | macos::EVENT_THEME_CHANGED => {
                        wake_koi(w);
                        c.sync_to_ui(w);
                        apply_window_chrome(w);
                    }
                    macos::EVENT_REFRESH => {
                        c.cal_state.update_today(current_local_date());
                        c.sync_to_ui(w);
                    }
                    _ => {}
                });
                if event == macos::EVENT_REFRESH {
                    request_visible_calendars(weak, RELOAD_SYNTHETIC.with(std::cell::Cell::get));
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_glyph_matches_network_words_only() {
        assert!(looks_offline(
            "Microsoft Graph request failed: Connection refused"
        ));
        assert!(looks_offline("Google Calendar request timed out"));
        assert!(looks_offline("DNS lookup failed"));
        // The transport's own messages, which every network failure reaches the cards as.
        assert!(looks_offline("HTTPS request failed or timed out"));
        assert!(looks_offline("Authentication request failed or timed out"));
        assert!(looks_offline(
            "Response is too large, incomplete, or timed out"
        ));
        assert!(!looks_offline("Sign-in expired; reconnect your account"));
        assert!(!looks_offline(
            "Calendar was disconnected by an administrator"
        ));
        assert!(!looks_offline(""));
    }

    #[test]
    fn slint_still_needs_the_native_window_icon() {
        // Slint 1.18.1's winit backend drops icons built from pixel buffers (see
        // `WindowIcon`). Any Slint update, a patch release included, may fix that: check
        // whether `Image::from_rgba8` icons reach the window on their own, and if they do,
        // remove `WindowIcon` instead of updating the version here.
        let lock = include_str!("../../../Cargo.lock");
        let versions: Vec<&str> = lock
            .split("[[package]]")
            .filter(|package| {
                package
                    .lines()
                    .any(|line| line.trim() == "name = \"slint\"")
            })
            .filter_map(|package| {
                package
                    .lines()
                    .find_map(|line| line.trim().strip_prefix("version = "))
            })
            .collect();
        assert_eq!(
            versions,
            ["\"1.18.1\""],
            "Slint changed: re-check whether WindowIcon is still needed"
        );
    }

    #[cfg(windows)]
    #[test]
    fn tray_is_sent_only_changed_inputs_and_keeps_them_only_on_success() {
        let date = |day| {
            IconInputs::new(
                TrayIconMode::DateOnly,
                false,
                day,
                Weekday::Monday,
                (9, 0),
                TimeFormat::H24,
                true,
            )
        };
        let (third, fourth) = (date(3), date(4));
        // Unchanged inputs are not sent again.
        assert_eq!(
            sync_tray(Some(third), third, || unreachable!()),
            Some(third)
        );
        // Changed inputs are sent and kept when the tray takes them.
        assert_eq!(sync_tray(Some(third), fourth, || true), Some(fourth));
        assert_eq!(sync_tray(None, third, || true), Some(third));
        // A failed send keeps what the tray still shows, so the next sync tries again.
        assert_eq!(sync_tray(Some(third), fourth, || false), Some(third));
        assert_eq!(sync_tray(None, third, || false), None);
    }

    #[cfg(windows)]
    #[test]
    fn window_icon_key_changes_only_with_what_the_mode_draws() {
        let key = |mode, weekday, hour_min| {
            IconInputs::new(mode, false, 3, weekday, hour_min, TimeFormat::H24, true)
        };
        let date = TrayIconMode::DateOnly;
        assert_eq!(
            key(date, Weekday::Monday, (9, 0)),
            key(date, Weekday::Tuesday, (9, 1))
        );
        let weekday = TrayIconMode::WeekdayAndDate;
        assert_eq!(
            key(weekday, Weekday::Monday, (9, 0)),
            key(weekday, Weekday::Monday, (9, 1))
        );
        assert_ne!(
            key(weekday, Weekday::Monday, (9, 0)),
            key(weekday, Weekday::Tuesday, (9, 0))
        );
        let time = TrayIconMode::TimeAndDate;
        assert_ne!(
            key(time, Weekday::Monday, (9, 0)),
            key(time, Weekday::Monday, (9, 1))
        );
        assert_ne!(
            key(date, Weekday::Monday, (9, 0)),
            key(time, Weekday::Monday, (9, 0))
        );
        let key_with = |mode, weekday, hour_min, format| {
            IconInputs::new(mode, false, 3, weekday, hour_min, format, true)
        };
        assert_eq!(
            key_with(date, Weekday::Monday, (9, 0), TimeFormat::H24),
            key_with(date, Weekday::Monday, (9, 0), TimeFormat::H12)
        );
        assert_eq!(
            key_with(weekday, Weekday::Monday, (9, 0), TimeFormat::H24),
            key_with(weekday, Weekday::Monday, (9, 0), TimeFormat::H12)
        );
        assert_ne!(
            key_with(time, Weekday::Monday, (9, 0), TimeFormat::H24),
            key_with(time, Weekday::Monday, (9, 0), TimeFormat::H12)
        );
    }

    #[test]
    fn panicking_calendar_load_becomes_an_error_instead_of_unwinding() {
        let result = run_load_guarded(|| panic!("provider exploded"));
        assert!(result.is_err());
        let ok = run_load_guarded(|| lightcal::calendars::CalendarLoad {
            snapshot: ProviderSnapshot::synthetic(LocalDate::new(2026, 1, 1).unwrap()),
            accounts: Vec::new(),
            ics_feed_errors: Default::default(),
            storage_issue: None,
        });
        assert!(ok.is_ok());
    }

    #[test]
    fn reload_requested_while_busy_is_remembered_once_and_replayed() {
        assert!(!take_pending_reload());
        assert!(!start_or_defer_reload(true));
        assert!(!start_or_defer_reload(true));
        assert!(take_pending_reload());
        assert!(!take_pending_reload());
        assert!(!start_or_defer_reload(true));
        // Starting a load consumes the pending request.
        assert!(start_or_defer_reload(false));
        assert!(!take_pending_reload());
    }

    #[test]
    fn watchdog_expires_only_the_current_loading_request() {
        assert!(watchdog_should_expire(5, 5, true));
        assert!(!watchdog_should_expire(6, 5, true));
        assert!(!watchdog_should_expire(5, 5, false));
    }

    #[test]
    fn stale_result_never_releases_a_newer_requests_guard() {
        assert!(stale_result_releases_guard(4, 4));
        assert!(!stale_result_releases_guard(5, 4));
    }

    fn test_entry(state: lightcal::calendars::account::AccountState) -> AccountEntry {
        AccountEntry {
            provider: RefreshProvider::Microsoft,
            key: "legacy".into(),
            account_id: None,
            label: None,
            state,
            error: String::new(),
            skipped: 0,
            client_id: None,
            client_secret: None,
            inline_notice: None,
            prune_missing_once: false,
        }
    }

    fn unavailable() -> lightcal::calendars::account::MicrosoftAccountState {
        lightcal::calendars::account::MicrosoftAccountState::Unavailable {
            saved_credentials: true,
        }
    }

    #[test]
    fn expiry_unlocks_restores_account_and_keeps_the_request_alive() {
        use lightcal::calendars::account::AccountState as S;
        let mut loading = true;
        let mut accounts = vec![test_entry(S::Checking)];
        let mut before = Some(vec![test_entry(unavailable())]);
        let request = 7;
        assert!(expire_load(
            request,
            request,
            &mut loading,
            &mut accounts,
            &mut before
        ));
        assert!(!loading);
        assert_eq!(accounts[0].state, unavailable());
        assert!(before.is_none());
        // Late result after expiry: the request id is unchanged, so it is still applied.
        assert!(result_is_visible(request, request, true));
        // A second expiry for the same request is a no-op.
        assert!(!expire_load(
            request,
            request,
            &mut loading,
            &mut accounts,
            &mut before
        ));
    }

    #[test]
    fn late_result_is_dropped_when_a_newer_request_exists() {
        // Request 7 expired, then request 8 started: 7's late result is stale and must not
        // release request 8's guard.
        assert!(!result_is_visible(8, 7, true));
        assert!(!stale_result_releases_guard(8, 7));
        // Same request but the user moved to another month: dropped, guard released.
        assert!(!result_is_visible(7, 7, false));
        assert!(stale_result_releases_guard(7, 7));
    }

    #[test]
    fn restore_only_replaces_a_checking_account() {
        use lightcal::calendars::account::AccountState as S;
        let mut accounts = vec![test_entry(S::Checking)];
        let mut before = Some(vec![test_entry(unavailable())]);
        restore_accounts_after_check(&mut accounts, &mut before);
        assert_eq!(accounts[0].state, unavailable());
        assert!(before.is_none());

        let mut accounts = vec![test_entry(S::Disconnected)];
        let mut before = Some(vec![test_entry(unavailable())]);
        restore_accounts_after_check(&mut accounts, &mut before);
        assert_eq!(accounts[0].state, S::Disconnected);
        assert!(before.is_none());
    }

    #[test]
    fn panicking_worker_yields_an_error() {
        let result: Result<(), String> = run_guarded(|| panic!("worker exploded"));
        assert!(result.is_err());
        assert_eq!(run_guarded(|| 5).unwrap(), 5);
    }

    #[test]
    fn target_logical_size_matches_compact_and_settings_specs() {
        assert_eq!(target_logical_size(false, 456.0), (376.0, 456.0));
        assert_eq!(target_logical_size(false, 468.0), (376.0, 468.0));
        assert_eq!(target_logical_size(true, 456.0), (476.0, 456.0));
        assert_eq!(target_logical_size(true, 468.0), (476.0, 468.0));
    }

    #[test]
    fn work_area_anchors_all_window_sizes_above_taskbar_without_clipping() {
        let area = lightcal::platform::WorkArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1032,
        };
        for settings in [false, true] {
            let (lw, lh) = target_logical_size(settings, 468.0);
            let pw = (lw as i32) + 16;
            let ph = (lh as i32) + 44;
            let (x, y) = area.anchor_by_tray(lightcal::platform::TaskbarEdge::Bottom, pw, ph, 12);
            assert!(x >= area.x + 8);
            assert!(y >= area.y + 8);
            assert!(x + pw <= area.x + area.width - 8);
            assert!(y + ph <= area.y + area.height - 8);
        }
    }

    #[test]
    fn apply_system_font_uses_ibm_plex_sans_and_preserves_cjk_fallbacks() {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        slint::platform::set_platform(Box::new(lightcal::snapshot::HeadlessPlatform { window }))
            .unwrap();
        let ui = AppWindow::new().unwrap();
        for locale in [
            LocaleCode::En,
            LocaleCode::Ru,
            LocaleCode::Uk,
            LocaleCode::De,
            LocaleCode::Es,
            LocaleCode::Fr,
            LocaleCode::PtBr,
        ] {
            apply_system_font(&ui, locale);
            assert_eq!(ui.global::<Theme>().get_font_family(), "IBM Plex Sans");
        }
        apply_system_font(&ui, LocaleCode::ZhHans);
        let expected_zh = if cfg!(target_os = "macos") {
            "PingFang SC"
        } else if yahei_installed() {
            "Microsoft YaHei UI"
        } else {
            "IBM Plex Sans"
        };
        assert_eq!(ui.global::<Theme>().get_font_family(), expected_zh);

        apply_system_font(&ui, LocaleCode::Ja);
        assert_eq!(
            ui.global::<Theme>().get_font_family(),
            if cfg!(target_os = "macos") {
                "Hiragino Sans"
            } else {
                "IBM Plex Sans"
            }
        );

        apply_system_font(&ui, LocaleCode::Ko);
        assert_eq!(
            ui.global::<Theme>().get_font_family(),
            if cfg!(target_os = "macos") {
                "Apple SD Gothic Neo"
            } else {
                "IBM Plex Sans"
            }
        );
    }

    #[test]
    fn parse_snapshot_cli_args_handles_filters_scales_and_errors() {
        let to_args = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        assert_eq!(parse_snapshot_cli_args(&to_args(&["lightcal"])), Ok(None));

        // Allows dash-prefixed suffix filters like `-dark` and `--filter=` syntax.
        assert_eq!(
            parse_snapshot_cli_args(&to_args(&[
                "lightcal",
                "--render-snapshots",
                "target/out",
                "--scale",
                "2",
                "--filter",
                "-dark",
            ])),
            Ok(Some(SnapshotCliArgs {
                out_dir: std::path::PathBuf::from("target/out"),
                scale: 2,
                filter: Some("-dark".into()),
            }))
        );

        // Empty output directory falls back to default; last --filter wins in CLI order.
        assert_eq!(
            parse_snapshot_cli_args(&to_args(&[
                "lightcal",
                "--render-snapshots",
                "",
                "--filter=first",
                "--scale=3",
                "--filter",
                "-ru",
            ])),
            Ok(Some(SnapshotCliArgs {
                out_dir: std::path::PathBuf::from("target/snapshots"),
                scale: 3,
                filter: Some("-ru".into()),
            }))
        );

        // Missing or empty filter values fail fast instead of rendering everything.
        assert!(parse_snapshot_cli_args(&to_args(&[
            "lightcal",
            "--render-snapshots",
            "target/out",
            "--filter",
        ]))
        .is_err());
        assert!(parse_snapshot_cli_args(&to_args(&[
            "lightcal",
            "--render-snapshots",
            "target/out",
            "--filter=",
        ]))
        .is_err());
        assert!(parse_snapshot_cli_args(&to_args(&[
            "lightcal",
            "--render-snapshots",
            "target/out",
            "--filter",
            "--scale",
            "2",
        ]))
        .is_err());

        // Missing, invalid, or out-of-range --scale values fail fast.
        for bad_scale in [
            vec!["lightcal", "--render-snapshots", "target/out", "--scale"],
            vec![
                "lightcal",
                "--render-snapshots",
                "target/out",
                "--scale=abc",
            ],
            vec![
                "lightcal",
                "--render-snapshots",
                "target/out",
                "--scale",
                "0",
            ],
            vec![
                "lightcal",
                "--render-snapshots",
                "target/out",
                "--scale",
                "5",
            ],
        ] {
            assert!(parse_snapshot_cli_args(&to_args(&bad_scale)).is_err());
        }
    }
}
