//! Versioned JSON preferences with atomic replacement and isolated test directories.

use calendar_core::{Weekday, WeekdaySet};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
/// Maximum number of preserved copies of unreadable or newer-schema files.
const MAX_PRESERVED_FILES: usize = 5;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MenuWeekday {
    Off,
    #[default]
    Short,
    Full,
}

pub const CURRENT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayIconMode {
    #[default]
    DateOnly,
    WeekdayAndDate,
    TimeAndDate,
}

/// Size of the day numbers in the calendar grid (14, 16 or 18 logical px).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DateSize {
    #[default]
    Standard,
    Large,
    Larger,
}

/// The clock that times are shown and typed in (Settings › Calendar › Time format).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeFormat {
    #[default]
    #[serde(rename = "24h")]
    H24,
    #[serde(rename = "12h")]
    H12,
}

/// Calendar background/header decoration (mutually exclusive; ADR 0013 & ADR 0020).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalendarDecoration {
    #[default]
    None,
    Koi,
    Garland,
}

impl CalendarDecoration {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Koi => "koi",
            Self::Garland => "garland",
        }
    }

    /// True when `value` is a name this build understands (case-insensitive).
    fn recognises(value: &str) -> bool {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "none" | "koi" | "garland" | "snow"
        )
    }

    pub fn from_str_lossy(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "koi" => Self::Koi,
            "garland" | "snow" => Self::Garland,
            _ => Self::None,
        }
    }
}

fn lenient_decoration<'de, D>(deserializer: D) -> Result<CalendarDecoration, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::String(value) => CalendarDecoration::from_str_lossy(&value),
        _ => CalendarDecoration::default(),
    })
}

fn lenient_date_size<'de, D>(deserializer: D) -> Result<DateSize, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::String(value) => DateSize::from_str_lossy(&value),
        _ => DateSize::default(),
    })
}

fn lenient_time_format<'de, D>(deserializer: D) -> Result<TimeFormat, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::String(value) => TimeFormat::from_str_lossy(&value),
        _ => TimeFormat::default(),
    })
}

fn lenient_theme<'de, D>(deserializer: D) -> Result<ThemePreference, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::String(value) => ThemePreference::from_str_lossy(&value),
        _ => ThemePreference::default(),
    })
}

fn lenient_tray_mode<'de, D>(deserializer: D) -> Result<TrayIconMode, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::String(value) => TrayIconMode::from_str_lossy(&value),
        _ => TrayIconMode::default(),
    })
}

impl TrayIconMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DateOnly => "date_only",
            Self::WeekdayAndDate => "weekday_and_date",
            Self::TimeAndDate => "time_and_date",
        }
    }

    /// True when `value` is a name or alias this build understands (case-insensitive).
    fn recognises(value: &str) -> bool {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "date_only"
                | "weekday_and_date"
                | "weekday"
                | "weekday-date"
                | "time_and_date"
                | "time"
                | "time-date"
        )
    }

    pub fn from_str_lossy(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "weekday_and_date" | "weekday" | "weekday-date" => Self::WeekdayAndDate,
            "time_and_date" | "time" | "time-date" => Self::TimeAndDate,
            _ => Self::DateOnly,
        }
    }
}

impl ThemePreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// True when `value` is a name this build understands (case-insensitive).
    fn recognises(value: &str) -> bool {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "system" | "light" | "dark"
        )
    }

    pub fn from_str_lossy(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }
}

impl DateSize {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Large => "large",
            Self::Larger => "larger",
        }
    }

    /// True when `value` is a name this build understands (case-insensitive).
    fn recognises(value: &str) -> bool {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "standard" | "large" | "larger"
        )
    }

    pub fn from_str_lossy(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "large" => Self::Large,
            "larger" => Self::Larger,
            _ => Self::Standard,
        }
    }
}

impl TimeFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::H24 => "24h",
            Self::H12 => "12h",
        }
    }

    /// True when `value` is a name this build understands (case-insensitive).
    fn recognises(value: &str) -> bool {
        matches!(value.trim().to_ascii_lowercase().as_str(), "24h" | "12h")
    }

    pub fn from_str_lossy(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "12h" => Self::H12,
            _ => Self::H24,
        }
    }
}

/// Supported UI locales (`en` is always the default and fallback).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LocaleCode {
    #[serde(rename = "en")]
    #[default]
    En,
    #[serde(rename = "ru")]
    Ru,
    #[serde(rename = "es")]
    Es,
    #[serde(rename = "ja")]
    Ja,
    #[serde(rename = "de")]
    De,
    #[serde(rename = "fr")]
    Fr,
    #[serde(rename = "pt-BR")]
    PtBr,
    #[serde(rename = "uk")]
    Uk,
    #[serde(rename = "zh-Hans")]
    ZhHans,
    #[serde(rename = "ko")]
    Ko,
}

impl LocaleCode {
    /// Every locale in language-menu order: English first, then Latin, Cyrillic and CJK
    /// scripts, each sorted by its own name.
    pub const ALL: [LocaleCode; 10] = [
        Self::En,
        Self::De,
        Self::Es,
        Self::Fr,
        Self::PtBr,
        Self::Ru,
        Self::Uk,
        Self::Ja,
        Self::Ko,
        Self::ZhHans,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ru => "ru",
            Self::Es => "es",
            Self::Ja => "ja",
            Self::De => "de",
            Self::Fr => "fr",
            Self::PtBr => "pt-BR",
            Self::Uk => "uk",
            Self::ZhHans => "zh-Hans",
            Self::Ko => "ko",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Ru => "Русский",
            Self::Es => "Español",
            Self::Ja => "日本語",
            Self::De => "Deutsch",
            Self::Fr => "Français",
            Self::PtBr => "Português (Brasil)",
            Self::Uk => "Українська",
            Self::ZhHans => "简体中文",
            Self::Ko => "한국어",
        }
    }

    pub fn from_code_or_default(code: &str) -> Self {
        match code.trim().to_ascii_lowercase().as_str() {
            "ru" => Self::Ru,
            "es" => Self::Es,
            "ja" => Self::Ja,
            "de" => Self::De,
            "fr" => Self::Fr,
            "pt-br" | "pt_br" | "pt" => Self::PtBr,
            "uk" => Self::Uk,
            "zh-hans" | "zh_hans" | "zh-cn" | "zh" => Self::ZhHans,
            "ko" => Self::Ko,
            _ => Self::En,
        }
    }
}

const fn default_true() -> bool {
    true
}

fn default_microsoft_client_id() -> String {
    option_env!("LIGHTCAL_MICROSOFT_CLIENT_ID")
        .unwrap_or("")
        .to_string()
}

fn default_google_client_id() -> String {
    option_env!("LIGHTCAL_GOOGLE_CLIENT_ID")
        .unwrap_or("")
        .to_string()
}

fn default_google_client_secret() -> String {
    String::new()
}

/// Read one assignment from a dotenv file. Values are not logged.
pub fn env_assignment(text: &str, key: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .find(|(name, _)| name.trim() == key)
        .map(|(_, value)| {
            value
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_string()
        })
        .filter(|value| !value.is_empty())
}

/// Process environment, then a `.env` file beside the working directory or the executable.
/// The value is returned in memory and is not written to logs.
pub fn local_env_value(key: &str) -> String {
    if let Ok(value) = std::env::var(key) {
        let value = value
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .to_string();
        if !value.is_empty() {
            return value;
        }
    }
    let mut roots = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            roots.push(parent.to_path_buf());
        }
    }
    for mut dir in roots {
        for _ in 0..6 {
            if let Ok(text) = std::fs::read_to_string(dir.join(".env")) {
                if let Some(value) = env_assignment(&text, key) {
                    return value;
                }
            }
            if !dir.pop() {
                break;
            }
        }
    }
    String::new()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub mac_weekday: MenuWeekday,
    #[serde(alias = "mac_show_year")]
    pub mac_show_month: bool,
    pub schema_version: u32,
    pub language: String,
    #[serde(deserialize_with = "lenient_theme")]
    pub theme: ThemePreference,
    pub first_weekday: Weekday,
    pub gray_weekdays_bits: u8,
    pub show_weekday: bool,
    pub show_week_numbers: bool,
    #[serde(deserialize_with = "lenient_tray_mode")]
    pub tray_icon_mode: TrayIconMode,
    #[serde(default)]
    pub tray_icon_monochrome: bool,
    pub start_with_windows: bool,
    pub global_shortcut: Option<String>,
    pub selected_calendar_ids: BTreeSet<String>,
    pub taskbar_window_pos: Option<(i32, i32)>,
    #[serde(default = "default_true")]
    pub highlight_current_month: bool,
    #[serde(default = "default_true")]
    pub show_event_dots: bool,
    // Koi swimming behind the calendar grid (ADR 0013); kept synced for legacy compatibility.
    #[serde(default)]
    pub show_koi: bool,
    // Mutually exclusive calendar decoration (ADR 0020).
    #[serde(default, deserialize_with = "lenient_decoration")]
    pub decoration: CalendarDecoration,
    #[serde(deserialize_with = "lenient_date_size")]
    pub date_size: DateSize,
    #[serde(deserialize_with = "lenient_time_format")]
    pub time_format: TimeFormat,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(skip, default = "default_microsoft_client_id")]
    pub microsoft_client_id: String,
    #[serde(skip, default = "default_google_client_id")]
    pub google_client_id: String,
    #[serde(skip, default = "default_google_client_secret")]
    pub google_client_secret: String,
    #[serde(default)]
    pub windows_calendars_enabled: bool,
    #[serde(default)]
    pub auto_install_updates: bool,
    /// Whether the local On this PC calendar was selected once (ADR 0017). Missing in
    /// older files, so an upgrade selects it a single time and the user's choice sticks.
    #[serde(default)]
    pub local_calendar_offered: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            mac_weekday: MenuWeekday::Short,
            mac_show_month: true,
            schema_version: CURRENT_SCHEMA_VERSION,
            // Required by docs/features.md: default to English ("en") on a fresh installation,
            // even on a non-English OS.
            language: LocaleCode::En.as_str().to_string(),
            theme: ThemePreference::System,
            first_weekday: Weekday::Monday,
            gray_weekdays_bits: WeekdaySet::default_weekends().bits(),
            show_weekday: true,
            show_week_numbers: true,
            tray_icon_mode: TrayIconMode::DateOnly,
            tray_icon_monochrome: false,
            start_with_windows: false,
            global_shortcut: None,
            // First connection selects none until the user chooses.
            selected_calendar_ids: BTreeSet::new(),
            taskbar_window_pos: None,
            highlight_current_month: true,
            show_event_dots: true,
            show_koi: false,
            decoration: CalendarDecoration::None,
            date_size: DateSize::Standard,
            time_format: TimeFormat::H24,
            auto_check_updates: true,
            microsoft_client_id: default_microsoft_client_id(),
            google_client_id: default_google_client_id(),
            google_client_secret: default_google_client_secret(),
            windows_calendars_enabled: false,
            auto_install_updates: false,
            local_calendar_offered: false,
        }
    }
}

impl Preferences {
    pub fn locale(&self) -> LocaleCode {
        LocaleCode::from_code_or_default(&self.language)
    }

    pub fn set_locale(&mut self, locale: LocaleCode) {
        self.language = locale.as_str().to_string();
    }

    pub fn gray_weekdays(&self) -> WeekdaySet {
        WeekdaySet::from_bits(self.gray_weekdays_bits)
    }

    pub fn set_gray_weekdays(&mut self, set: WeekdaySet) {
        self.gray_weekdays_bits = set.bits();
    }

    pub fn set_decoration(&mut self, decoration: CalendarDecoration) {
        self.decoration = decoration;
        self.show_koi = decoration == CalendarDecoration::Koi;
    }

    /// Returns the active decoration on `today`, hiding `Garland` outside Dec 1 – Mar 1
    /// without mutating the user's saved `decoration` preference.
    pub fn effective_decoration(&self, today: calendar_core::LocalDate) -> CalendarDecoration {
        if self.decoration == CalendarDecoration::Garland
            && !calendar_core::is_winter_garland_season(today)
        {
            CalendarDecoration::None
        } else {
            self.decoration
        }
    }
}

fn has_schema_version(value: &serde_json::Value) -> bool {
    value.get("schema_version").is_some()
}

#[derive(Default)]
struct Deviations {
    /// Keys this build does not write.
    unknown_keys: bool,
    /// Known keys whose value could not be understood and fell back to a default.
    /// Benign canonicalization (case, ordering, duplicates) is not counted.
    fallback_values: bool,
}

impl Deviations {
    fn any(&self) -> bool {
        self.unknown_keys || self.fallback_values
    }
}

/// Returns true when a `google:` or `graph:` calendar ID already carries an account key
/// (`legacy:` or 8 lowercase hex characters followed by `:`).
pub fn is_account_scoped_calendar_id(id: &str) -> bool {
    let rest = id
        .strip_prefix("google:")
        .or_else(|| id.strip_prefix("graph:"));
    let Some(rest) = rest else {
        return true;
    };
    if rest.starts_with("legacy:") {
        return true;
    }
    let bytes = rest.as_bytes();
    bytes.len() > 9
        && bytes[8] == b':'
        && bytes[..8]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}

/// Rewrites legacy `google:{calendarId}` and `graph:{calendarId}` IDs to the `legacy`
/// account key (ADR 0018). Already-scoped IDs and other providers are returned unchanged.
pub fn migrate_selected_calendar_id(id: &str) -> String {
    if is_account_scoped_calendar_id(id) {
        return id.to_string();
    }
    if let Some(rest) = id.strip_prefix("google:") {
        format!("google:legacy:{rest}")
    } else if let Some(rest) = id.strip_prefix("graph:") {
        format!("graph:legacy:{rest}")
    } else {
        id.to_string()
    }
}

/// Applies [`migrate_selected_calendar_id`] in place across a selection set.
pub fn migrate_selected_calendar_ids(ids: &mut BTreeSet<String>) {
    if ids.iter().all(|id| is_account_scoped_calendar_id(id)) {
        return;
    }
    let migrated: BTreeSet<String> = ids
        .iter()
        .map(|id| migrate_selected_calendar_id(id))
        .collect();
    *ids = migrated;
}

/// True when `raw` differs from `canonical` only by normalization that loses nothing.
fn is_benign_normalization(
    key: &str,
    raw: &serde_json::Value,
    canonical: &serde_json::Value,
) -> bool {
    match key {
        "theme" => raw.as_str().is_some_and(ThemePreference::recognises),
        "tray_icon_mode" => raw.as_str().is_some_and(TrayIconMode::recognises),
        "decoration" => raw.as_str().is_some_and(CalendarDecoration::recognises),
        "date_size" => raw.as_str().is_some_and(DateSize::recognises),
        "time_format" => raw.as_str().is_some_and(TimeFormat::recognises),
        "selected_calendar_ids" => match (raw.as_array(), canonical.as_array()) {
            (Some(raw), Some(canonical)) => {
                let raw_migrated: BTreeSet<String> = raw
                    .iter()
                    .filter_map(|item| item.as_str().map(migrate_selected_calendar_id))
                    .collect();
                let canonical_set: BTreeSet<String> = canonical
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect();
                raw.iter().all(|item| item.is_string()) && raw_migrated == canonical_set
            }
            _ => false,
        },
        _ => false,
    }
}

/// Compares the raw file against the canonical serialization of what it parsed to.
/// Keys missing from the file are fine; unknown keys and values that fell back to a default
/// are not an exact round trip.
fn deviations(raw: &serde_json::Value, parsed: &Preferences) -> Deviations {
    let mut result = Deviations::default();
    let (serde_json::Value::Object(file), Ok(serde_json::Value::Object(expected))) =
        (raw, serde_json::to_value(parsed))
    else {
        result.fallback_values = true;
        return result;
    };
    for (key, value) in file {
        match expected.get(key) {
            None => result.unknown_keys = true,
            Some(canonical)
                if canonical != value && !is_benign_normalization(key, value, canonical) =>
            {
                result.fallback_values = true;
            }
            Some(_) => {}
        }
    }
    result
}

/// Why a load produced a warning; rendered in English by `LoadOutcome::warning`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum WarningKind {
    Unreadable(String),
    NewerSchema(u64),
    MissingSchema,
    ResetValues,
    Malformed(String),
}

impl WarningKind {
    fn message(&self, locale: LocaleCode) -> String {
        use LocaleCode::{De, En, Es, Fr, Ja, Ko, PtBr, Ru, Uk, ZhHans};
        let n = CURRENT_SCHEMA_VERSION;
        match (self, locale) {
            (Self::Unreadable(e), En) => format!("Could not read preferences file: {e}"),
            (Self::Unreadable(e), Ru) => format!("Не удалось прочитать файл настроек: {e}"),
            (Self::Unreadable(e), Es) => {
                format!("No se pudo leer el archivo de preferencias: {e}")
            }
            (Self::Unreadable(e), Ja) => format!("設定ファイルを読み込めませんでした: {e}"),
            (Self::NewerSchema(v), En) => format!(
                "Preferences schema v{v} is newer than supported v{n}; the original file is kept and safe defaults were loaded."
            ),
            (Self::NewerSchema(v), Ru) => format!(
                "Схема настроек v{v} новее поддерживаемой v{n}; исходный файл сохранён, загружены безопасные значения по умолчанию."
            ),
            (Self::NewerSchema(v), Es) => format!(
                "El esquema de preferencias v{v} es más reciente que el compatible v{n}; se conserva el archivo original y se cargaron valores predeterminados seguros."
            ),
            (Self::NewerSchema(v), Ja) => format!(
                "設定のスキーマ v{v} は対応バージョン v{n} より新しいため、元のファイルは保持し、安全な既定値を読み込みました。"
            ),
            (Self::MissingSchema, En) => "Preferences file has no schema_version; a copy is kept and safe defaults were loaded.".into(),
            (Self::MissingSchema, Ru) => "В файле настроек нет schema_version; копия сохранена, загружены безопасные значения по умолчанию.".into(),
            (Self::MissingSchema, Es) => "El archivo de preferencias no tiene schema_version; se conserva una copia y se cargaron valores predeterminados seguros.".into(),
            (Self::MissingSchema, Ja) => "設定ファイルに schema_version がないため、コピーを保持し、安全な既定値を読み込みました。".into(),
            (Self::ResetValues, En) => "Some settings were not recognised and were reset; the original file is kept.".into(),
            (Self::ResetValues, Ru) => "Некоторые настройки не распознаны и сброшены; исходный файл сохранён.".into(),
            (Self::ResetValues, Es) => "Algunos ajustes no se reconocieron y se restablecieron; se conserva el archivo original.".into(),
            (Self::ResetValues, Ja) => "認識できない設定があったため初期値に戻しました。元のファイルは保持されています。".into(),
            (Self::Malformed(e), En) => format!(
                "Malformed preferences file ({e}); a copy is kept and safe defaults were loaded."
            ),
            (Self::Malformed(e), Ru) => format!(
                "Файл настроек повреждён ({e}); копия сохранена, загружены безопасные значения по умолчанию."
            ),
            (Self::Malformed(e), Es) => format!(
                "Archivo de preferencias dañado ({e}); se conserva una copia y se cargaron valores predeterminados seguros."
            ),
            (Self::Malformed(e), Ja) => format!(
                "設定ファイルが壊れています ({e})。コピーを保持し、安全な既定値を読み込みました。"
            ),
            (Self::Unreadable(e), De) => format!("Die Einstellungsdatei konnte nicht gelesen werden: {e}"),
            (Self::NewerSchema(v), De) => format!(
                "Das Einstellungsschema v{v} ist neuer als das unterstützte v{n}; die Originaldatei bleibt erhalten und sichere Standardwerte wurden geladen."
            ),
            (Self::MissingSchema, De) => "Die Einstellungsdatei hat keine schema_version; eine Kopie bleibt erhalten und sichere Standardwerte wurden geladen.".into(),
            (Self::ResetValues, De) => "Einige Einstellungen wurden nicht erkannt und zurückgesetzt; die Originaldatei bleibt erhalten.".into(),
            (Self::Malformed(e), De) => format!(
                "Beschädigte Einstellungsdatei ({e}); eine Kopie bleibt erhalten und sichere Standardwerte wurden geladen."
            ),
            (Self::Unreadable(e), Fr) => format!("Impossible de lire le fichier de préférences\u{a0}: {e}"),
            (Self::NewerSchema(v), Fr) => format!(
                "Le schéma de préférences v{v} est plus récent que la version prise en charge v{n}\u{a0}; le fichier d’origine est conservé et des valeurs par défaut sûres ont été chargées."
            ),
            (Self::MissingSchema, Fr) => "Le fichier de préférences n’a pas de schema_version\u{a0}; une copie est conservée et des valeurs par défaut sûres ont été chargées.".into(),
            (Self::ResetValues, Fr) => "Certains paramètres n’ont pas été reconnus et ont été réinitialisés\u{a0}; le fichier d’origine est conservé.".into(),
            (Self::Malformed(e), Fr) => format!(
                "Fichier de préférences endommagé ({e})\u{a0}; une copie est conservée et des valeurs par défaut sûres ont été chargées."
            ),
            (Self::Unreadable(e), PtBr) => format!("Não foi possível ler o arquivo de preferências: {e}"),
            (Self::NewerSchema(v), PtBr) => format!(
                "O esquema de preferências v{v} é mais recente que o suportado v{n}; o arquivo original foi mantido e valores padrão seguros foram carregados."
            ),
            (Self::MissingSchema, PtBr) => "O arquivo de preferências não tem schema_version; uma cópia foi mantida e valores padrão seguros foram carregados.".into(),
            (Self::ResetValues, PtBr) => "Algumas configurações não foram reconhecidas e foram redefinidas; o arquivo original foi mantido.".into(),
            (Self::Malformed(e), PtBr) => format!(
                "Arquivo de preferências corrompido ({e}); uma cópia foi mantida e valores padrão seguros foram carregados."
            ),
            (Self::Unreadable(e), Uk) => format!("Не вдалося прочитати файл налаштувань: {e}"),
            (Self::NewerSchema(v), Uk) => format!(
                "Схема налаштувань v{v} новіша за підтримувану v{n}; початковий файл збережено, завантажено безпечні типові значення."
            ),
            (Self::MissingSchema, Uk) => "У файлі налаштувань немає schema_version; копію збережено, завантажено безпечні типові значення.".into(),
            (Self::ResetValues, Uk) => "Деякі налаштування не розпізнано й скинуто; початковий файл збережено.".into(),
            (Self::Malformed(e), Uk) => format!(
                "Файл налаштувань пошкоджено ({e}); копію збережено, завантажено безпечні типові значення."
            ),
            (Self::Unreadable(e), ZhHans) => format!("无法读取设置文件：{e}"),
            (Self::NewerSchema(v), ZhHans) => format!(
                "设置架构 v{v} 比支持的 v{n} 更新；已保留原始文件并加载安全的默认值。"
            ),
            (Self::MissingSchema, ZhHans) => "设置文件缺少 schema_version；已保留副本并加载安全的默认值。".into(),
            (Self::ResetValues, ZhHans) => "部分设置无法识别，已重置；原始文件已保留。".into(),
            (Self::Malformed(e), ZhHans) => format!(
                "设置文件已损坏（{e}）；已保留副本并加载安全的默认值。"
            ),
            (Self::Unreadable(e), Ko) => format!("설정 파일을 읽을 수 없습니다: {e}"),
            (Self::NewerSchema(v), Ko) => format!(
                "설정 스키마 v{v}이(가) 지원되는 v{n}보다 최신입니다. 원본 파일은 보관하고 안전한 기본값을 불러왔습니다."
            ),
            (Self::MissingSchema, Ko) => "설정 파일에 schema_version이 없습니다. 사본을 보관하고 안전한 기본값을 불러왔습니다.".into(),
            (Self::ResetValues, Ko) => "일부 설정을 인식할 수 없어 초기화했습니다. 원본 파일은 보관되어 있습니다.".into(),
            (Self::Malformed(e), Ko) => format!(
                "설정 파일이 손상되었습니다({e}). 사본을 보관하고 안전한 기본값을 불러왔습니다."
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadOutcome {
    pub preferences: Preferences,
    /// English warning text, kept for compatibility; see `localized_warning`.
    pub warning: Option<String>,
    warning_kind: Option<WarningKind>,
    /// When a malformed or newer schema file was encountered, atomic saves must not
    /// silently clobber the user's original `preferences.json` unless explicitly updated.
    pub recovered_from_error: bool,
}

impl LoadOutcome {
    fn new(preferences: Preferences, kind: Option<WarningKind>, recovered: bool) -> Self {
        Self {
            preferences,
            warning: kind.as_ref().map(|kind| kind.message(LocaleCode::En)),
            warning_kind: kind,
            recovered_from_error: recovered,
        }
    }

    /// The same warning in the language of the loaded preferences. Detail text from the
    /// parser or the OS stays untranslated.
    pub fn localized_warning(&self) -> Option<String> {
        self.warning_kind
            .as_ref()
            .map(|kind| kind.message(self.preferences.locale()))
    }
}

/// Resolves the writable data directory, honoring `LIGHTCAL_DATA_DIR` first.
pub fn resolve_data_dir() -> PathBuf {
    if let Ok(custom) = env::var("LIGHTCAL_DATA_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    #[cfg(windows)]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            return PathBuf::from(appdata).join("Lightcal");
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = env::var_os("HOME") {
        return PathBuf::from(home).join("Library/Application Support/Lightcal");
    }
    env::temp_dir().join("lightcal-data")
}

pub struct PreferencesStore {
    dir: PathBuf,
}

impl PreferencesStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn from_env() -> Self {
        Self::new(resolve_data_dir())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn file_path(&self) -> PathBuf {
        self.dir.join("preferences.json")
    }

    pub fn last_good_path(&self) -> PathBuf {
        self.dir.join("preferences.last_good.json")
    }

    /// Existing preserved copies (`preferences.preserved-<unix-seconds>[-n].json`), oldest first.
    pub fn preserved_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = fs::read_dir(&self.dir)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                    .filter(|path| {
                        path.file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| {
                                name.starts_with("preferences.preserved-")
                                    && name.ends_with(".json")
                            })
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort_by_key(|path| preserved_sort_key(path));
        files
    }

    fn preserve_existing(&self, source: &Path) {
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let mut files = self.preserved_files();
        let next_attempt = files
            .iter()
            .filter_map(|p| preserved_order(p))
            .filter(|(s, _)| *s == seconds)
            .map(|(_, a)| a + 1)
            .max()
            .unwrap_or(0);
        for attempt in next_attempt..next_attempt + 1000 {
            let name = if attempt == 0 {
                format!("preferences.preserved-{seconds}.json")
            } else {
                format!("preferences.preserved-{seconds}-{attempt}.json")
            };
            let destination = self.dir.join(name);
            if destination.exists() {
                continue;
            }
            if fs::copy(source, &destination).is_ok() {
                files.push(destination);
                files.sort_by_key(|path| preserved_sort_key(path));
                break;
            }
            return;
        }
        if files.len() > MAX_PRESERVED_FILES {
            for stale in &files[..files.len() - MAX_PRESERVED_FILES] {
                let _ = fs::remove_file(stale);
            }
        }
    }

    /// Loads preferences from disk. On missing file, returns defaults cleanly.
    /// On malformed JSON or unsupported newer `schema_version`, preserves the original
    /// file, attempts to read `preferences.last_good.json` or safe defaults, and returns
    /// a user-visible warning.
    pub fn load(&self) -> LoadOutcome {
        let path = self.file_path();
        if !path.exists() {
            return LoadOutcome::new(Preferences::default(), None, false);
        }

        let raw = match read_bounded_preferences(&path) {
            Ok(Some(s)) => s,
            Ok(None) => {
                return LoadOutcome::new(
                    self.load_last_good_or_default(),
                    Some(WarningKind::Malformed(
                        "Preferences file exceeds 1 MiB".into(),
                    )),
                    true,
                );
            }
            Err(err) => {
                return LoadOutcome::new(
                    Preferences::default(),
                    Some(WarningKind::Unreadable(err.to_string())),
                    true,
                );
            }
        };

        let value = serde_json::from_str::<serde_json::Value>(&raw).ok();

        // First inspect schema_version if valid JSON object.
        if let Some(ver) = value
            .as_ref()
            .and_then(|val| val.get("schema_version"))
            .and_then(|v| v.as_u64())
        {
            if ver > CURRENT_SCHEMA_VERSION as u64 {
                return LoadOutcome::new(
                    self.load_last_good_or_default(),
                    Some(WarningKind::NewerSchema(ver)),
                    true,
                );
            }
        }

        // A JSON document without `schema_version` is not a preferences file (for example `{}`).
        if value.as_ref().is_some_and(|val| !has_schema_version(val)) {
            return LoadOutcome::new(
                self.load_last_good_or_default(),
                Some(WarningKind::MissingSchema),
                true,
            );
        }

        match serde_json::from_str::<Preferences>(&raw) {
            Ok(mut prefs) => {
                let missing_decoration = value
                    .as_ref()
                    .and_then(|val| val.as_object())
                    .is_some_and(|obj| !obj.contains_key("decoration"));
                if missing_decoration && prefs.show_koi {
                    prefs.decoration = CalendarDecoration::Koi;
                }
                migrate_selected_calendar_ids(&mut prefs.selected_calendar_ids);
                let fell_back = value
                    .as_ref()
                    .is_some_and(|val| deviations(val, &prefs).fallback_values);
                prefs.show_koi = prefs.decoration == CalendarDecoration::Koi;
                // Normalize language code to supported set (fallback to "en").
                prefs.language = LocaleCode::from_code_or_default(&prefs.language)
                    .as_str()
                    .to_string();
                prefs.gray_weekdays_bits &= 0b0111_1111;
                LoadOutcome::new(prefs, fell_back.then_some(WarningKind::ResetValues), false)
            }
            Err(err) => LoadOutcome::new(
                self.load_last_good_or_default(),
                Some(WarningKind::Malformed(err.to_string())),
                true,
            ),
        }
    }

    fn load_last_good_or_default(&self) -> Preferences {
        let backup = self.last_good_path();
        if let Ok(raw) = fs::read_to_string(backup) {
            if let Ok(mut prefs) = serde_json::from_str::<Preferences>(&raw) {
                let missing_decoration = serde_json::from_str::<serde_json::Value>(&raw)
                    .ok()
                    .and_then(|v| v.as_object().map(|obj| !obj.contains_key("decoration")))
                    .unwrap_or(false);
                if missing_decoration && prefs.show_koi {
                    prefs.decoration = CalendarDecoration::Koi;
                }
                migrate_selected_calendar_ids(&mut prefs.selected_calendar_ids);
                prefs.show_koi = prefs.decoration == CalendarDecoration::Koi;
                prefs.language = LocaleCode::from_code_or_default(&prefs.language)
                    .as_str()
                    .to_string();
                prefs.gray_weekdays_bits &= 0b0111_1111;
                return prefs;
            }
        }
        Preferences::default()
    }

    /// Writes preferences atomically via a temporary file and retains `preferences.last_good.json`.
    pub fn save(&self, prefs: &Preferences) -> Result<(), String> {
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("Failed to create config directory: {e}"))?;

        let target = self.file_path();
        let tmp = self.dir.join(format!(
            "preferences.json.{}-{}.tmp",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let last_good = self.last_good_path();

        let serialized = serde_json::to_string_pretty(prefs)
            .map_err(|e| format!("Failed to serialize preferences: {e}"))?;

        {
            let mut f = fs::File::create(&tmp)
                .map_err(|e| format!("Failed to create temporary preferences file: {e}"))?;
            f.write_all(serialized.as_bytes())
                .map_err(|e| format!("Failed to write temporary preferences file: {e}"))?;
            f.sync_all()
                .map_err(|e| format!("Failed to flush temporary preferences file: {e}"))?;
        }

        // Keep the user's original file when it cannot be read as current preferences, so
        // recovering with defaults never silently destroys it.
        if target.exists() {
            let exact = read_bounded_preferences(&target)
                .ok()
                .flatten()
                .is_some_and(|existing_raw| {
                    serde_json::from_str::<serde_json::Value>(&existing_raw)
                        .ok()
                        .zip(serde_json::from_str::<Preferences>(&existing_raw).ok())
                        .is_some_and(|(value, mut existing)| {
                            migrate_selected_calendar_ids(&mut existing.selected_calendar_ids);
                            existing.schema_version <= CURRENT_SCHEMA_VERSION
                                && has_schema_version(&value)
                                && !deviations(&value, &existing).any()
                        })
                });
            if !exact {
                self.preserve_existing(&target);
            }
        }

        fs::rename(&tmp, &target).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Failed to replace preferences file: {e}")
        })?;
        // last_good always mirrors the file just written, so recovery restores the latest save.
        let _ = fs::copy(&target, &last_good);
        Ok(())
    }
}

const MAX_PREFERENCES_BYTES: u64 = 1024 * 1024;

fn read_bounded_preferences(path: &Path) -> std::io::Result<Option<String>> {
    use std::io::Read;
    let file = fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(MAX_PREFERENCES_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PREFERENCES_BYTES {
        return Ok(None);
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Oldest first: by the `<seconds>-<attempt>` suffix, then by name.
fn preserved_sort_key(path: &Path) -> (Option<(u64, u32)>, Option<std::ffi::OsString>) {
    (
        preserved_order(path),
        path.file_name().map(|name| name.to_os_string()),
    )
}

fn preserved_order(path: &Path) -> Option<(u64, u32)> {
    let name = path.file_name()?.to_str()?;
    let rest = name
        .strip_prefix("preferences.preserved-")?
        .strip_suffix(".json")?;
    match rest.split_once('-') {
        Some((seconds, attempt)) => Some((seconds.parse().ok()?, attempt.parse().ok()?)),
        None => Some((rest.parse().ok()?, 0)),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn old_menu_year_preference_migrates_to_month() {
        let prefs: super::Preferences = serde_json::from_str(r#"{"mac_show_year":true}"#).unwrap();
        assert!(prefs.mac_show_month);
        let saved = serde_json::to_value(prefs).unwrap();
        assert_eq!(saved["mac_show_month"], true);
        assert!(saved.get("mac_show_year").is_none());
    }

    #[test]
    fn legacy_calendar_ids_migrate_cleanly_without_warnings_or_preserved_copies() {
        let dir = unique_temp_dir("legacy-cal-ids");
        let store = PreferencesStore::new(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let raw = r#"{
            "schema_version": 1,
            "selected_calendar_ids": [
                "google:primary",
                "google:alex@example.com",
                "google:a1b2c3d4:shared@group.v.calendar.google.com",
                "google:legacy:already",
                "graph:AAMkAGI2",
                "graph:deadbeef:AAMkOther",
                "ics:feed-1",
                "local"
            ]
        }"#;
        std::fs::write(store.file_path(), raw).unwrap();

        let loaded = store.load();
        assert!(
            loaded.warning.is_none(),
            "unexpected warning: {:?}",
            loaded.warning
        );
        let ids = &loaded.preferences.selected_calendar_ids;
        assert!(ids.contains("google:legacy:primary"));
        assert!(ids.contains("google:legacy:alex@example.com"));
        assert!(ids.contains("google:a1b2c3d4:shared@group.v.calendar.google.com"));
        assert!(ids.contains("google:legacy:already"));
        assert!(ids.contains("graph:legacy:AAMkAGI2"));
        assert!(ids.contains("graph:deadbeef:AAMkOther"));
        assert!(ids.contains("ics:feed-1"));
        assert!(ids.contains("local"));

        // Saving after migration must not preserve a spurious backup copy.
        store.save(&loaded.preferences).unwrap();
        assert!(store.preserved_files().is_empty());

        // Downgrade round-trip: v1 save keeping new-format IDs does not double-prefix.
        let reloaded = store.load();
        assert!(reloaded.warning.is_none());
        assert_eq!(reloaded.preferences.selected_calendar_ids, *ids);
        let _ = fs::remove_dir_all(&dir);
    }

    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        env::temp_dir().join(format!("lightcal-test-{label}-{nanos}"))
    }

    #[test]
    fn fresh_install_defaults_to_english_and_weekends() {
        let dir = unique_temp_dir("fresh");
        let store = PreferencesStore::new(&dir);
        let outcome = store.load();
        assert_eq!(outcome.preferences.language, "en");
        assert_eq!(outcome.preferences.locale(), LocaleCode::En);
        assert!(!outcome.preferences.start_with_windows);
        assert!(outcome.preferences.global_shortcut.is_none());
        assert!(outcome.preferences.selected_calendar_ids.is_empty());
        assert_eq!(
            outcome.preferences.gray_weekdays(),
            WeekdaySet::default_weekends()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn roundtrip_save_and_reload() {
        let dir = unique_temp_dir("roundtrip");
        let store = PreferencesStore::new(&dir);
        let mut prefs = Preferences::default();
        prefs.set_locale(LocaleCode::Ja);
        prefs.theme = ThemePreference::Dark;
        prefs.first_weekday = Weekday::Sunday;
        prefs.set_gray_weekdays(WeekdaySet::from_slice(&[
            Weekday::Friday,
            Weekday::Saturday,
        ]));
        prefs.selected_calendar_ids.insert("cal-work".into());

        store.save(&prefs).unwrap();
        let loaded = store.load();
        assert!(loaded.warning.is_none());
        assert_eq!(loaded.preferences, prefs);
        assert!(store.last_good_path().exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_or_newer_schema_preserves_original_and_recovers() {
        let dir = unique_temp_dir("corrupt");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);

        // Save a valid last-known-good state first.
        let mut good = Preferences::default();
        good.set_locale(LocaleCode::Ru);
        store.save(&good).unwrap();

        // Corrupt preferences.json.
        fs::write(store.file_path(), "{ not valid json ").unwrap();
        let outcome = store.load();
        assert!(outcome.recovered_from_error);
        assert!(outcome.warning.is_some());
        assert_eq!(outcome.preferences.locale(), LocaleCode::Ru);
        // Loading never rewrites the file; the next save preserves it.
        assert_eq!(
            fs::read_to_string(store.file_path()).unwrap(),
            "{ not valid json "
        );

        // Newer schema version.
        fs::write(
            store.file_path(),
            r#"{"schema_version": 99, "language": "es"}"#,
        )
        .unwrap();
        let newer_outcome = store.load();
        assert!(newer_outcome.recovered_from_error);
        assert!(newer_outcome.warning.unwrap().contains("schema v99"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_assignment_reads_the_named_value_and_ignores_comments() {
        let text = "\
OTHER=1
# LIGHTCAL_GOOGLE_CLIENT_SECRET=commented
LIGHTCAL_GOOGLE_CLIENT_SECRET=\"desktop-secret\"
";
        assert_eq!(
            env_assignment(text, "LIGHTCAL_GOOGLE_CLIENT_SECRET").as_deref(),
            Some("desktop-secret")
        );
        assert!(env_assignment(text, "MISSING").is_none());
    }

    #[test]
    fn tray_mode_ui_values_survive_persistence() {
        let dir = unique_temp_dir("tray_modes");
        let store = PreferencesStore::new(&dir);
        for (value, expected) in [
            ("date", TrayIconMode::DateOnly),
            ("weekday-date", TrayIconMode::WeekdayAndDate),
            ("time-date", TrayIconMode::TimeAndDate),
        ] {
            let prefs = Preferences {
                tray_icon_mode: TrayIconMode::from_str_lossy(value),
                ..Preferences::default()
            };
            assert_eq!(prefs.tray_icon_mode, expected);
            store.save(&prefs).unwrap();
            assert_eq!(store.load().preferences.tray_icon_mode, expected);
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn new_preferences_backward_compatibility_and_roundtrip() {
        let dir = unique_temp_dir("new_prefs");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);

        // Obsolete view selection is ignored while other preferences survive.
        let legacy_json = r#"{
            "schema_version": 1,
            "language": "en",
            "theme": "dark",
            "first_weekday": "monday",
            "gray_weekdays_bits": 96,
            "show_weekday": true,
            "show_week_numbers": true,
            "start_with_windows": false,
            "global_shortcut": null,
            "default_view_mode": "expanded",
            "update_channel": "preview",
            "microsoft_client_id": "obsolete-user-editable-value",
            "selected_calendar_ids": []
        }"#;
        fs::write(store.file_path(), legacy_json).unwrap();
        let loaded = store.load();
        assert!(loaded.warning.is_none());
        assert!(loaded.preferences.highlight_current_month);
        assert_eq!(
            loaded.preferences.microsoft_client_id,
            default_microsoft_client_id()
        );
        assert!(loaded.preferences.show_event_dots);
        assert!(!loaded.preferences.show_koi);
        assert_eq!(loaded.preferences.decoration, CalendarDecoration::None);
        assert_eq!(loaded.preferences.date_size, DateSize::Standard);
        assert!(loaded.preferences.auto_check_updates);

        // Now modify and roundtrip
        let mut modified = loaded.preferences;
        modified.highlight_current_month = false;
        modified.show_event_dots = false;
        modified.set_decoration(CalendarDecoration::Koi);
        modified.date_size = DateSize::Larger;
        modified.auto_check_updates = false;

        store.save(&modified).unwrap();
        let reloaded = store.load();
        assert_eq!(reloaded.preferences, modified);
        assert!(!fs::read_to_string(store.file_path())
            .unwrap()
            .contains("default_view_mode"));
        // The update channel was never offered in Settings and is no longer kept.
        assert!(!fs::read_to_string(store.file_path())
            .unwrap()
            .contains("update_channel"));
        assert!(!fs::read_to_string(store.file_path())
            .unwrap()
            .contains("microsoft_client_id"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_after_recovery_preserves_original_under_unique_names() {
        let dir = unique_temp_dir("preserve");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);
        fs::write(store.file_path(), "{ broken original").unwrap();
        let loaded = store.load();
        assert!(loaded.recovered_from_error);
        store.save(&loaded.preferences).unwrap();
        let preserved = store.preserved_files();
        assert_eq!(preserved.len(), 1);
        assert_eq!(
            fs::read_to_string(&preserved[0]).unwrap(),
            "{ broken original"
        );

        // Newer schema, saved repeatedly, is preserved without clobbering and capped at 5.
        for index in 0..8 {
            fs::write(
                store.file_path(),
                format!(r#"{{"schema_version": 99, "n": {index}}}"#),
            )
            .unwrap();
            store.save(&Preferences::default()).unwrap();
        }
        let preserved = store.preserved_files();
        assert_eq!(preserved.len(), MAX_PRESERVED_FILES);
        assert!(preserved
            .iter()
            .any(|path| fs::read_to_string(path).unwrap().contains(r#""n": 7"#)));
        assert!(fs::read_dir(&dir).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_enum_values_and_missing_fields_fall_back_per_field() {
        let dir = unique_temp_dir("lenient");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);
        fs::write(
            store.file_path(),
            r#"{"schema_version": 1, "theme": "sepia", "tray_icon_mode": 7, "language": "ja", "show_event_dots": false, "date_size": "huge"}"#,
        )
        .unwrap();
        let loaded = store.load();
        assert!(loaded.warning.is_some());
        assert!(!loaded.recovered_from_error);
        assert_eq!(loaded.preferences.theme, ThemePreference::System);
        assert_eq!(loaded.preferences.tray_icon_mode, TrayIconMode::DateOnly);
        assert_eq!(loaded.preferences.date_size, DateSize::Standard);
        assert_eq!(loaded.preferences.locale(), LocaleCode::Ja);
        assert!(!loaded.preferences.show_event_dots);
        assert!(loaded.preferences.highlight_current_month);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn time_format_defaults_to_24_hours_and_round_trips() {
        for format in [TimeFormat::H24, TimeFormat::H12] {
            assert_eq!(TimeFormat::from_str_lossy(format.as_str()), format);
        }
        let load = |json: &str| {
            let raw: serde_json::Value = serde_json::from_str(json).unwrap();
            let parsed: Preferences = serde_json::from_value(raw.clone()).unwrap();
            let reset = deviations(&raw, &parsed).fallback_values;
            (parsed.time_format, reset)
        };
        // Files from before the setting keep the 24-hour clock.
        assert_eq!(load(r#"{"schema_version": 1}"#), (TimeFormat::H24, false));
        assert_eq!(load(r#"{"time_format": "12H"}"#), (TimeFormat::H12, false));
        assert_eq!(load(r#"{"time_format": "beats"}"#), (TimeFormat::H24, true));
        assert_eq!(load(r#"{"time_format": 12}"#), (TimeFormat::H24, true));
        let saved = serde_json::to_value(Preferences {
            time_format: TimeFormat::H12,
            ..Preferences::default()
        })
        .unwrap();
        assert_eq!(saved["time_format"], "12h");
    }

    #[test]
    fn date_size_round_trips_and_loads_case_insensitively() {
        for size in [DateSize::Standard, DateSize::Large, DateSize::Larger] {
            assert_eq!(DateSize::from_str_lossy(size.as_str()), size);
        }
        assert_eq!(DateSize::from_str_lossy("huge"), DateSize::Standard);

        let dir = unique_temp_dir("date-size");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);
        fs::write(
            store.file_path(),
            r#"{"schema_version": 1, "date_size": "LARGE"}"#,
        )
        .unwrap();
        let loaded = store.load();
        assert!(loaded.warning.is_none());
        assert_eq!(loaded.preferences.date_size, DateSize::Large);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_enum_value_warns_and_original_is_preserved_on_save() {
        let dir = unique_temp_dir("unknown_enum");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);
        let original = r#"{"schema_version": 1, "theme": "sepia"}"#;
        fs::write(store.file_path(), original).unwrap();
        let loaded = store.load();
        assert!(loaded.warning.is_some());
        assert!(!loaded.recovered_from_error);
        assert_eq!(loaded.preferences.theme, ThemePreference::System);
        store.save(&loaded.preferences).unwrap();
        let preserved = store.preserved_files();
        assert_eq!(preserved.len(), 1);
        assert_eq!(fs::read_to_string(&preserved[0]).unwrap(), original);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_key_is_preserved_on_save_without_load_warning() {
        let dir = unique_temp_dir("unknown_key");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);
        fs::write(
            store.file_path(),
            r#"{"schema_version": 1, "from_newer_build": true}"#,
        )
        .unwrap();
        let loaded = store.load();
        assert!(loaded.warning.is_none());
        store.save(&loaded.preferences).unwrap();
        assert_eq!(store.preserved_files().len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn object_without_schema_version_warns_and_is_preserved() {
        let dir = unique_temp_dir("no_schema");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);
        for original in ["{}", r#"{"unrelated": 1}"#] {
            fs::write(store.file_path(), original).unwrap();
            let loaded = store.load();
            assert!(loaded.warning.is_some(), "{original}");
            assert!(loaded.recovered_from_error);
            store.save(&loaded.preferences).unwrap();
            assert!(store
                .preserved_files()
                .iter()
                .any(|path| fs::read_to_string(path).unwrap() == original));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_alias_and_unsorted_ids_load_without_warning_or_preservation() {
        let dir = unique_temp_dir("benign");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);
        fs::write(
            store.file_path(),
            r#"{"schema_version": 1, "theme": "Dark", "tray_icon_mode": "WEEKDAY", "selected_calendar_ids": ["b", "a", "b"]}"#,
        )
        .unwrap();
        let loaded = store.load();
        assert!(loaded.warning.is_none());
        assert!(loaded.localized_warning().is_none());
        assert_eq!(loaded.preferences.theme, ThemePreference::Dark);
        assert_eq!(loaded.preferences.selected_calendar_ids.len(), 2);
        store.save(&loaded.preferences).unwrap();
        assert!(store.preserved_files().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrong_typed_enum_value_warns() {
        let dir = unique_temp_dir("wrong_type");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);
        fs::write(
            store.file_path(),
            r#"{"schema_version": 1, "theme": 3, "selected_calendar_ids": ["a"]}"#,
        )
        .unwrap();
        assert!(store.load().warning.is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn locale_codes_round_trip_and_accept_aliases() {
        for locale in LocaleCode::ALL {
            assert_eq!(LocaleCode::from_code_or_default(locale.as_str()), locale);
        }
        for (code, expected) in [
            ("pt-BR", LocaleCode::PtBr),
            ("pt-br", LocaleCode::PtBr),
            ("pt_BR", LocaleCode::PtBr),
            ("pt", LocaleCode::PtBr),
            ("zh-Hans", LocaleCode::ZhHans),
            ("zh_hans", LocaleCode::ZhHans),
            ("zh-CN", LocaleCode::ZhHans),
            ("zh", LocaleCode::ZhHans),
            (" UK ", LocaleCode::Uk),
            ("zh-TW", LocaleCode::En),
            ("pt-PT", LocaleCode::En),
        ] {
            assert_eq!(LocaleCode::from_code_or_default(code), expected, "{code}");
        }

        let dir = unique_temp_dir("locale_aliases");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);
        for (saved, canonical) in [("pt-BR", "pt-BR"), ("zh-cn", "zh-Hans"), ("ko", "ko")] {
            fs::write(
                store.file_path(),
                format!(r#"{{"schema_version": 1, "language": "{saved}"}}"#),
            )
            .unwrap();
            let loaded = store.load();
            assert_eq!(loaded.preferences.language, canonical);
            assert!(loaded.warning.is_none(), "{saved}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn localized_warning_follows_the_loaded_language() {
        let dir = unique_temp_dir("localized_warning");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);
        for (code, expected) in [
            ("ru", "Некоторые настройки"),
            ("es", "Algunos ajustes"),
            ("ja", "認識できない設定"),
            ("de", "Einige Einstellungen"),
            ("fr", "Certains paramètres"),
            ("pt-BR", "Algumas configurações"),
            ("uk", "Деякі налаштування"),
            ("zh-Hans", "部分设置"),
            ("ko", "일부 설정"),
            ("en", "Some settings were not recognised"),
        ] {
            fs::write(
                store.file_path(),
                format!(r#"{{"schema_version": 1, "language": "{code}", "theme": "sepia"}}"#),
            )
            .unwrap();
            let loaded = store.load();
            assert!(loaded.localized_warning().unwrap().starts_with(expected));
            assert!(loaded
                .warning
                .as_deref()
                .unwrap()
                .starts_with("Some settings were not recognised"));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_warning_kind_has_text_in_every_locale() {
        let kinds = [
            WarningKind::Unreadable("e".into()),
            WarningKind::NewerSchema(99),
            WarningKind::MissingSchema,
            WarningKind::ResetValues,
            WarningKind::Malformed("e".into()),
        ];
        for kind in &kinds {
            let english = kind.message(LocaleCode::En);
            for locale in LocaleCode::ALL {
                let text = kind.message(locale);
                assert!(!text.is_empty());
                if locale != LocaleCode::En {
                    assert_ne!(text, english);
                }
            }
        }
        assert!(WarningKind::NewerSchema(99)
            .message(LocaleCode::Ru)
            .contains("v99"));
    }

    #[test]
    fn exact_valid_file_has_no_warning_and_no_preserved_copy() {
        let dir = unique_temp_dir("exact");
        let store = PreferencesStore::new(&dir);
        let prefs = Preferences {
            theme: ThemePreference::Dark,
            selected_calendar_ids: BTreeSet::from(["a".to_string()]),
            ..Preferences::default()
        };
        store.save(&prefs).unwrap();
        let loaded = store.load();
        assert!(loaded.warning.is_none());
        assert!(!loaded.recovered_from_error);
        store.save(&loaded.preferences).unwrap();
        store.save(&loaded.preferences).unwrap();
        assert!(store.preserved_files().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn preserved_cap_holds_for_unknown_enum_files() {
        let dir = unique_temp_dir("enum_cap");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);
        for index in 0..8 {
            fs::write(
                store.file_path(),
                format!(r#"{{"schema_version": 1, "theme": "sepia{index}"}}"#),
            )
            .unwrap();
            store.save(&Preferences::default()).unwrap();
        }
        assert_eq!(store.preserved_files().len(), MAX_PRESERVED_FILES);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn last_good_mirrors_the_latest_save() {
        let dir = unique_temp_dir("last-good-latest");
        let store = PreferencesStore::new(&dir);
        let mut prefs = Preferences::default();
        store.save(&prefs).unwrap();
        prefs.theme = ThemePreference::Dark;
        store.save(&prefs).unwrap();
        prefs.first_weekday = Weekday::Sunday;
        store.save(&prefs).unwrap();
        assert_eq!(
            fs::read(store.last_good_path()).unwrap(),
            fs::read(store.file_path()).unwrap()
        );
        // A damaged main file recovers the latest save, not an earlier one.
        fs::write(store.file_path(), "{ not json").unwrap();
        assert_eq!(store.load().preferences, prefs);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn preserved_order_sorts_by_timestamp_and_attempt_not_mtime() {
        assert_eq!(
            preserved_order(Path::new("preferences.preserved-100.json")),
            Some((100, 0))
        );
        assert_eq!(
            preserved_order(Path::new("preferences.preserved-100-2.json")),
            Some((100, 2))
        );
        assert!(
            preserved_order(Path::new("preferences.preserved-99-9.json"))
                < preserved_order(Path::new("preferences.preserved-100.json"))
        );
    }

    #[test]
    fn decoration_migrates_legacy_show_koi_and_respects_winter_season() {
        let dir = unique_temp_dir("decoration");
        fs::create_dir_all(&dir).unwrap();
        let store = PreferencesStore::new(&dir);

        // Legacy file with show_koi=true and no decoration field migrates cleanly without warning.
        fs::write(
            store.file_path(),
            r#"{"schema_version": 1, "show_koi": true}"#,
        )
        .unwrap();
        let migrated = store.load();
        assert!(migrated.warning.is_none());
        assert_eq!(migrated.preferences.decoration, CalendarDecoration::Koi);

        // Both `"garland"` and `"snow"` (case-insensitive) map to Garland cleanly without warning,
        // and conflicting `show_koi: true` is normalized to match `decoration`.
        fs::write(
            store.file_path(),
            r#"{"schema_version": 1, "decoration": "snow", "show_koi": true}"#,
        )
        .unwrap();
        let alias = store.load();
        assert!(alias.warning.is_none());
        assert_eq!(alias.preferences.decoration, CalendarDecoration::Garland);
        assert!(!alias.preferences.show_koi);

        // Unknown decoration falls back to None with warning.
        fs::write(
            store.file_path(),
            r#"{"schema_version": 1, "decoration": "sparkles"}"#,
        )
        .unwrap();
        let unknown = store.load();
        assert!(unknown.warning.is_some());
        assert_eq!(unknown.preferences.decoration, CalendarDecoration::None);

        // Saving Garland preserves it across off-season while effective_decoration hides it.
        let mut winter = Preferences::default();
        winter.set_decoration(CalendarDecoration::Garland);
        assert!(!winter.show_koi);
        store.save(&winter).unwrap();
        let reloaded = store.load();
        assert!(reloaded.warning.is_none());
        assert_eq!(reloaded.preferences.decoration, CalendarDecoration::Garland);

        let dec1 = calendar_core::LocalDate::new(2026, 12, 1).unwrap();
        let mar1 = calendar_core::LocalDate::new(2027, 3, 1).unwrap();
        let mar2 = calendar_core::LocalDate::new(2027, 3, 2).unwrap();
        let jul15 = calendar_core::LocalDate::new(2027, 7, 15).unwrap();
        assert_eq!(
            reloaded.preferences.effective_decoration(dec1),
            CalendarDecoration::Garland
        );
        assert_eq!(
            reloaded.preferences.effective_decoration(mar1),
            CalendarDecoration::Garland
        );
        assert_eq!(
            reloaded.preferences.effective_decoration(mar2),
            CalendarDecoration::None
        );
        assert_eq!(
            reloaded.preferences.effective_decoration(jul15),
            CalendarDecoration::None
        );
        assert_eq!(reloaded.preferences.decoration, CalendarDecoration::Garland);

        let _ = fs::remove_dir_all(&dir);
    }
}
