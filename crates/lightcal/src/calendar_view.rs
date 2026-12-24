//! Calendar popup presentation (ADR 0011): header text, shaded bands and the
//! selected day's agenda with now/next state, details, Copy and Open.
//! Calendar rules live in `calendar_core`; this module only formats them for Slint.

use crate::{mark_color, AppController, AppWindow};
use crate::{AgendaChipRow, AgendaEventItem, ShadedBand};
use calendar_core::{
    agenda_timings, local_minutes, next_occurrence_after, sort_agenda, split_local_minutes,
    AgendaTiming, CalendarOccurrence, LocalDate, MonthGrid,
};
use lightcal::clock::{format_clock, format_clock_range, parse_start};
use lightcal::i18n::{
    agenda_copy, catalog, format_date_line, format_duration, format_event_count, format_short_date,
    format_starts_in, month_name,
};
use lightcal::preferences::{LocaleCode, TimeFormat};
use slint::{Model, ModelRc, VecModel};
use std::{cell::RefCell, rc::Rc};

/// Identifies one occurrence on one agenda day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EventKey {
    date: LocalDate,
    source_id: String,
    event_id: String,
}

impl EventKey {
    const SEPARATOR: char = '\u{1f}';

    /// The key of the local event `event_id` on `date`.
    pub(crate) fn for_local(date: LocalDate, event_id: &str) -> Self {
        Self {
            date,
            source_id: lightcal::local_events::SOURCE_ID.to_string(),
            event_id: event_id.to_string(),
        }
    }

    /// The local event ID this key names, if it names one.
    pub(crate) fn local_event_id(&self) -> Option<&str> {
        (self.source_id == lightcal::local_events::SOURCE_ID).then_some(self.event_id.as_str())
    }

    fn for_event(date: LocalDate, event: &CalendarOccurrence) -> Self {
        Self {
            date,
            source_id: event.source_id.clone(),
            event_id: event.event_id.clone(),
        }
    }

    /// The row key handed to Slint: date, source and event id joined by U+001F.
    pub(crate) fn encode(&self) -> String {
        let d = self.date;
        let sep = Self::SEPARATOR;
        format!(
            "{}-{}-{}{sep}{}{sep}{}",
            d.year, d.month, d.day, self.source_id, self.event_id
        )
    }

    fn decode(raw: &str) -> Option<Self> {
        let mut parts = raw.splitn(3, Self::SEPARATOR);
        let mut date = parts.next()?.splitn(3, '-');
        let date = LocalDate::new(
            date.next()?.parse().ok()?,
            date.next()?.parse().ok()?,
            date.next()?.parse().ok()?,
        )?;
        Some(Self {
            date,
            source_id: parts.next()?.to_string(),
            event_id: parts.next()?.to_string(),
        })
    }
}

/// Agenda interaction state kept between UI syncs.
#[derive(Debug, Default)]
pub(crate) struct AgendaUiState {
    pub(crate) expanded: Option<EventKey>,
    pub(crate) copied: Option<EventKey>,
    /// The local event whose row asks "Delete event?".
    pub(crate) confirm_delete: Option<EventKey>,
    /// Increments on every Copy so a stale "Copied" timeout does not clear a newer one.
    pub(crate) copy_generation: u64,
    /// Fixed local wall-clock time ([`local_minutes`]) for tests and snapshots.
    pub(crate) now_override: Option<i64>,
    /// The event just expanded by a click, so only its details fade in. It lasts until those
    /// details have faded in (the panel reports it), or the day changes, or Settings opens,
    /// so a refresh right after the click cannot cancel the fade and details shown again
    /// later (rows rebuilt, another day and back, Settings and back) appear at once.
    pub(crate) fade: RefCell<Option<EventKey>>,
}

impl AppController {
    /// The selected day's events from checked calendars, all-day first.
    pub(crate) fn day_agenda(&self) -> Vec<CalendarOccurrence> {
        let mut events = self.cal_state.events_for_date(
            self.cal_state.selected_date,
            &self.provider.occurrences,
            &self.prefs.selected_calendar_ids,
        );
        sort_agenda(&mut events);
        events
    }

    /// The row key of the `index`-th event of the selected day (tests and snapshots).
    pub(crate) fn agenda_key_at(&self, index: usize) -> String {
        self.day_agenda()
            .get(index)
            .map(|event| EventKey::for_event(self.cal_state.selected_date, event).encode())
            .unwrap_or_default()
    }

    /// Resolves a row key from Slint to the current occurrence; `None` if it disappeared.
    pub(crate) fn agenda_key(&self, row_key: &str) -> Option<(EventKey, CalendarOccurrence)> {
        let key = EventKey::decode(row_key)?;
        if key.date != self.cal_state.selected_date {
            return None;
        }
        let event = self
            .day_agenda()
            .into_iter()
            .find(|event| event.source_id == key.source_id && event.event_id == key.event_id)?;
        Some((key, event))
    }

    /// Expands the event at `index`, or collapses it when it is already open.
    pub(crate) fn toggle_agenda_event(&mut self, row_key: &str) {
        let Some((key, _)) = self.agenda_key(row_key) else {
            return;
        };
        self.agenda.copied = None;
        self.agenda.confirm_delete = None;
        self.agenda.expanded = if self.agenda.expanded.as_ref() == Some(&key) {
            None
        } else {
            Some(key)
        };
        *self.agenda.fade.borrow_mut() = self.agenda.expanded.clone();
    }

    /// The details of `row_key` have faded in: no later rebuild fades them again.
    pub(crate) fn agenda_details_faded(&self, row_key: &str) {
        let mut fade = self.agenda.fade.borrow_mut();
        if fade.as_ref().map(EventKey::encode).as_deref() == Some(row_key) {
            *fade = None;
        }
    }

    /// Plain-text details of the event at `index` for the clipboard and the copy
    /// generation to pass to [`Self::clear_copied`]; marks the event copied.
    pub(crate) fn copy_agenda_event(&mut self, row_key: &str) -> Option<(String, u64)> {
        let (key, event) = self.agenda_key(row_key)?;
        let locale = self.prefs.locale();
        let mut lines = vec![self.event_title(&event).to_string()];
        let date = format_date_line(locale, self.cal_state.selected_date, true);
        lines.push(format!(
            "{date} · {}",
            detail_time(locale, self.prefs.time_format, &event)
        ));
        if let Some(location) = &event.location {
            lines.push(location.clone());
        }
        if let Some(note) = &event.note {
            lines.extend(note.lines().map(str::to_string));
        }
        lines.push(self.provider_line(&event));
        if let Some(link) = openable_link(&event) {
            lines.push(link.to_string());
        }
        self.agenda.copied = Some(key);
        self.agenda.copy_generation += 1;
        // Windows text controls expect CRLF line breaks.
        Some((lines.join("\r\n"), self.agenda.copy_generation))
    }

    /// Returns the Copy action to its normal label unless a newer copy happened.
    pub(crate) fn clear_copied(&mut self, generation: u64) -> bool {
        let current = self.agenda.copy_generation == generation && self.agenda.copied.is_some();
        if current {
            self.agenda.copied = None;
        }
        current
    }

    /// The validated provider page of the event at `index`.
    pub(crate) fn agenda_event_link(&self, row_key: &str) -> Option<String> {
        let (_, event) = self.agenda_key(row_key)?;
        openable_link(&event).map(String::from)
    }

    /// Selects the date of the first event after the selected day.
    pub(crate) fn go_next_event(&mut self) -> bool {
        let Some(date) = next_occurrence_after(
            self.cal_state.selected_date,
            &self.provider.occurrences,
            &self.prefs.selected_calendar_ids,
        )
        .map(|event| event.start_date) else {
            return false;
        };
        self.cal_state.select_date(date);
        true
    }

    fn now_minutes(&self) -> i64 {
        self.agenda.now_override.unwrap_or_else(|| {
            use chrono::{Datelike, Timelike};
            let now = chrono::Local::now();
            let date = LocalDate::new(now.year(), now.month() as u8, now.day() as u8)
                .unwrap_or(self.cal_state.today);
            local_minutes(date, now.hour() * 60 + now.minute())
        })
    }

    fn event_title<'a>(&self, event: &'a CalendarOccurrence) -> &'a str {
        if event.title.is_empty() {
            catalog(self.prefs.locale()).agenda_event_fallback
        } else {
            &event.title
        }
    }

    fn provider_line(&self, event: &CalendarOccurrence) -> String {
        let strings = catalog(self.prefs.locale());
        let source = self
            .provider
            .sources
            .iter()
            .find(|source| source.id == event.source_id);
        let name = source
            .map(|source| source.name.as_str())
            .unwrap_or(strings.agenda_calendar_fallback);
        let provider_for_source = if event.source_id.starts_with("google:") {
            Some(lightcal::secure_store::RefreshProvider::Google)
        } else if event.source_id.starts_with("graph:") {
            Some(lightcal::secure_store::RefreshProvider::Microsoft)
        } else {
            None
        };
        let provider = if let Some(kind) = provider_for_source {
            let count = self
                .accounts
                .iter()
                .filter(|acc| acc.provider == kind)
                .count();
            let account_label = source
                .map(|source| source.account_label.as_str())
                .filter(|label| !label.is_empty());
            if count >= 2 {
                if let Some(label) = account_label {
                    label
                } else {
                    match kind {
                        lightcal::secure_store::RefreshProvider::Google => "Google Calendar",
                        lightcal::secure_store::RefreshProvider::Microsoft => "Outlook",
                    }
                }
            } else {
                match kind {
                    lightcal::secure_store::RefreshProvider::Google => "Google Calendar",
                    lightcal::secure_store::RefreshProvider::Microsoft => "Outlook",
                }
            }
        } else if event.source_id.starts_with("ics:") {
            "ICS"
        } else {
            source
                .map(|source| source.account_label.as_str())
                .unwrap_or("")
        };
        if provider.is_empty() || provider == name {
            name.to_string()
        } else {
            format!("{name} · {provider}")
        }
    }

    /// Publishes the calendar popup's header, bands and agenda.
    pub(crate) fn sync_calendar_view(&self, ui: &AppWindow, grid: &MonthGrid) {
        let locale = self.prefs.locale();
        let strings = catalog(locale);
        let copy = agenda_copy(locale);
        let format = self.prefs.time_format;
        let state = &self.cal_state;
        let selected = state.selected_date;
        let is_today = selected == state.today;

        let month = grid.displayed_month;
        // Japanese, Chinese and Korean put the year first, with its own year mark.
        let year_mark = match locale {
            LocaleCode::Ja | LocaleCode::ZhHans => Some("年"),
            LocaleCode::Ko => Some("년"),
            _ => None,
        };
        ui.set_month_name_text(month_name(locale, month.month).into());
        ui.set_year_text(format!("{}{}", month.year, year_mark.unwrap_or_default()).into());
        ui.set_year_first(year_mark.is_some());
        // Animate the Today slot only when this change happens in front of the user, and
        // only with Windows Animation effects on.
        let motion = (self.on_screen)() && (self.animation_effects)();
        ui.set_header_motion(motion);
        crate::month_fade::show_month(ui, month, motion);
        ui.set_today_hidden(grid.is_current_month && is_today);
        ui.set_prev_month_label(copy.prev_month.into());
        ui.set_next_month_label(copy.next_month.into());
        ui.set_hide_to_tray_label(copy.hide_to_tray.into());
        ui.set_shaded_bands(ModelRc::new(VecModel::from(shaded_bands(
            &grid.gray_columns,
        ))));

        let events = self.day_agenda();
        let date_line = format_date_line(locale, selected, self.prefs.show_weekday);
        ui.set_agenda_title(
            if is_today {
                format!("{} · {date_line}", strings.today_button)
            } else {
                date_line
            }
            .into(),
        );
        ui.set_agenda_count(
            if events.is_empty() {
                String::new()
            } else {
                format_event_count(locale, events.len())
            }
            .into(),
        );

        let timings = agenda_timings(&events, is_today, self.now_minutes());
        let local_access = self.local.access();
        let local_ready = !self.local.is_loading();
        let can_edit = local_ready && *local_access == lightcal::local_events::Access::Editable;
        let can_delete =
            local_ready && !matches!(local_access, lightcal::local_events::Access::Unavailable(_));
        let mut chips = Vec::new();
        let mut timed = Vec::new();
        let mut expanded_chip = None;
        for (index, (event, timing)) in events.iter().zip(timings).enumerate() {
            let key = EventKey::for_event(selected, event);
            let item = AgendaEventItem {
                index: index as i32,
                key: key.encode().into(),
                time_label: time_range(locale, format, event).into(),
                title: self.event_title(event).into(),
                calendar_name: self
                    .provider
                    .sources
                    .iter()
                    .find(|source| source.id == event.source_id)
                    .map(|source| source.name.as_str())
                    .unwrap_or(strings.agenda_calendar_fallback)
                    .into(),
                swatch: mark_color(&event.color_hex),
                all_day: event.is_all_day,
                dimmed: timing == AgendaTiming::Past,
                is_now: timing == AgendaTiming::Now,
                badge: match timing {
                    AgendaTiming::Now => copy.now.to_string(),
                    AgendaTiming::Next { minutes } => format_starts_in(locale, minutes),
                    _ => String::new(),
                }
                .into(),
                detail_time: detail_time(locale, format, event).into(),
                location: event.location.clone().unwrap_or_default().into(),
                provider_line: self.provider_line(event).into(),
                can_open: openable_link(event).is_some(),
                expanded: self.agenda.expanded.as_ref() == Some(&key),
                copied: self.agenda.copied.as_ref() == Some(&key),
                note: event.note.clone().unwrap_or_default().into(),
                is_local: key.local_event_id().is_some(),
                can_edit: key.local_event_id().is_some() && can_edit,
                can_delete: key.local_event_id().is_some() && can_delete,
                confirming: self.agenda.confirm_delete.as_ref() == Some(&key),
            };
            if event.is_all_day {
                if item.expanded {
                    expanded_chip = Some(item.clone());
                }
                chips.push(item);
            } else {
                timed.push(item);
            }
        }
        // 12-hour ranges vary a lot in length, so the time column fits the day's longest one.
        let time_ruler = match format {
            TimeFormat::H24 => Default::default(),
            TimeFormat::H12 => {
                widest_time_ruler(timed.iter().map(|item| item.time_label.as_str())).into()
            }
        };
        ui.set_agenda_time_ruler(time_ruler);
        let chip_rows: Vec<AgendaChipRow> = wrap_chips(chips)
            .into_iter()
            .map(|row| AgendaChipRow {
                chips: ModelRc::new(VecModel::from(row)),
            })
            .collect();
        ui.set_agenda_chip_rows(ModelRc::new(VecModel::from(chip_rows)));
        let fade_key = {
            let mut fade = self.agenda.fade.borrow_mut();
            if self.settings_open || fade.as_ref().is_some_and(|key| key.date != selected) {
                *fade = None;
            }
            fade.as_ref().map(EventKey::encode).unwrap_or_default()
        };
        ui.set_agenda_fade_key(fade_key.into());
        ui.set_agenda_has_expanded_chip(expanded_chip.is_some());
        ui.set_agenda_expanded_chip(expanded_chip.unwrap_or_default());
        let shown = ui.get_agenda_events();
        update_rows_in_place(
            &shown,
            timed,
            |a, b| a.key == b.key,
            |rows| ui.set_agenda_events(rows),
        );
        ui.set_agenda_empty(events.is_empty());
        ui.set_agenda_empty_text(format_event_count(locale, 0).into());
        let next = events
            .is_empty()
            .then(|| {
                next_occurrence_after(
                    selected,
                    &self.provider.occurrences,
                    &self.prefs.selected_calendar_ids,
                )
            })
            .flatten();
        ui.set_agenda_next_text(
            next.map(|event| {
                format!(
                    "{} {} · {} →",
                    copy.next_prefix,
                    format_short_date(locale, event.start_date),
                    self.event_title(event)
                )
            })
            .unwrap_or_default()
            .into(),
        );
        ui.set_agenda_now_label(copy.now.into());
        ui.set_agenda_copy_label(copy.copy.into());
        ui.set_agenda_copied_label(copy.copied.into());
        ui.set_agenda_open_label(copy.open.into());
    }
}

/// Wires the agenda's expand, Copy, Open and Next actions. `reload` refreshes
/// provider data after the Next link moves to another month.
pub(crate) fn connect_agenda_callbacks(
    ui: &AppWindow,
    ctrl: &Rc<RefCell<AppController>>,
    reload: impl Fn(slint::Weak<AppWindow>) + 'static,
) {
    use slint::ComponentHandle;
    {
        // Reported while Slint builds the panel, possibly during a sync that holds the
        // controller: then it is handled right after.
        let ctrl = Rc::clone(ctrl);
        ui.on_agenda_details_faded(move |row_key| match ctrl.try_borrow() {
            Ok(c) => c.agenda_details_faded(&row_key),
            Err(_) => {
                let ctrl = Rc::clone(&ctrl);
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    ctrl.borrow().agenda_details_faded(&row_key);
                });
            }
        });
    }
    {
        let ctrl = Rc::clone(ctrl);
        let weak = ui.as_weak();
        ui.on_toggle_agenda_event(move |row_key| {
            let mut c = ctrl.borrow_mut();
            c.toggle_agenda_event(&row_key);
            if let Some(w) = weak.upgrade() {
                c.sync_to_ui(&w);
            }
        });
    }
    {
        let ctrl = Rc::clone(ctrl);
        let weak = ui.as_weak();
        ui.on_copy_agenda_event(move |row_key| {
            let mut c = ctrl.borrow_mut();
            let Some((text, generation)) = c.copy_agenda_event(&row_key) else {
                return;
            };
            if lightcal::platform::windows::clipboard::copy_text(&text).is_err() {
                c.clear_copied(generation);
                return;
            }
            if let Some(w) = weak.upgrade() {
                c.sync_to_ui(&w);
            }
            let ctrl = Rc::downgrade(&ctrl);
            let weak = weak.clone();
            slint::Timer::single_shot(std::time::Duration::from_millis(1500), move || {
                let (Some(ctrl), Some(w)) = (ctrl.upgrade(), weak.upgrade()) else {
                    return;
                };
                let mut c = ctrl.borrow_mut();
                if c.clear_copied(generation) {
                    c.sync_to_ui(&w);
                }
            });
        });
    }
    {
        let ctrl = Rc::clone(ctrl);
        ui.on_open_agenda_event(move |row_key| {
            // Opened only on this click; the address is never fetched by Lightcal.
            if let Some(link) = ctrl.borrow().agenda_event_link(&row_key) {
                #[cfg(windows)]
                crate::open_allowed_browser_link(&link);
                #[cfg(not(windows))]
                let _ = link;
            }
        });
    }
    {
        let ctrl = Rc::clone(ctrl);
        let weak = ui.as_weak();
        ui.on_go_next_event(move || {
            let mut c = ctrl.borrow_mut();
            let previous_month = c.cal_state.displayed_month;
            if !c.go_next_event() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                c.sync_to_ui(&w);
            }
            let changed_month = previous_month != c.cal_state.displayed_month;
            drop(c);
            if changed_month {
                reload(weak.clone());
            }
        });
    }
}

/// Runs of adjacent shaded columns, so neighbouring days share one band.
pub(crate) fn shaded_bands(columns: &[bool; 7]) -> Vec<ShadedBand> {
    let mut bands: Vec<ShadedBand> = Vec::new();
    for (col, shaded) in columns.iter().enumerate() {
        if !shaded {
            continue;
        }
        match bands.last_mut() {
            Some(band) if band.start + band.span == col as i32 => band.span += 1,
            _ => bands.push(ShadedBand {
                start: col as i32,
                span: 1,
            }),
        }
    }
    bands
}

const NARROW_GLYPH: f32 = 6.6;
const WIDE_GLYPH: f32 = 12.0;

/// Estimated advance of `c` in a 12 px chip title.
/// Estimated width of a 12 px chip title. Emoji sequences count as one glyph: the
/// emoji-style selector U+FE0F widens only a narrow symbol before it (✈ in "✈️"), skin-tone
/// modifiers and the text-style selector add nothing, and a character joined by U+200D
/// (a family or profession emoji) adds nothing either.
fn text_width(text: &str) -> f32 {
    let mut total = 0.0;
    let mut previous = 0.0;
    let mut joined = false;
    for c in text.chars() {
        let width = match c {
            '\u{200D}' => {
                joined = true;
                continue;
            }
            // Combining marks draw on the character before them: a decomposed "é" (e +
            // U+0301) or the keycap in "1️⃣". They change nothing, not even `previous`.
            '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}' => continue,
            '\u{FE0E}' | '\u{1F3FB}'..='\u{1F3FF}' => 0.0,
            '\u{FE0F}' if previous == NARROW_GLYPH => WIDE_GLYPH - NARROW_GLYPH,
            '\u{FE0F}' => 0.0,
            _ if joined => 0.0,
            c if is_wide_glyph(c) => WIDE_GLYPH,
            _ => NARROW_GLYPH,
        };
        joined = false;
        total += width;
        previous = if c == '\u{FE0F}' { WIDE_GLYPH } else { width };
    }
    total
}

fn is_wide_glyph(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x115F
            // Symbols drawn as color emoji without a selector (Emoji_Presentation). Other
            // symbols in these blocks, such as ✓ ★ ✈, stay narrow unless U+FE0F follows.
            | 0x231A..=0x231B
            | 0x23E9..=0x23EC
            | 0x23F0
            | 0x23F3
            | 0x25FD..=0x25FE
            | 0x2614..=0x2615
            | 0x2648..=0x2653
            | 0x267F
            | 0x2693
            | 0x26A1
            | 0x26AA..=0x26AB
            | 0x26BD..=0x26BE
            | 0x26C4..=0x26C5
            | 0x26CE
            | 0x26D4
            | 0x26EA
            | 0x26F2..=0x26F3
            | 0x26F5
            | 0x26FA
            | 0x26FD
            | 0x2705
            | 0x270A..=0x270B
            | 0x2728
            | 0x274C
            | 0x274E
            | 0x2753..=0x2755
            | 0x2757
            | 0x2795..=0x2797
            | 0x27B0
            | 0x27BF
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
            | 0x2E80..=0x303E
            | 0x3040..=0x33BF
            | 0x3400..=0x4DBF
            | 0x4E00..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE6B
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F000..=0x1FAFF
            | 0x20000..=0x3FFFF
    )
}

/// Wraps chips into lines by an estimate of their 12 px width (328 px agenda, 8 px padding).
fn wrap_chips(chips: Vec<AgendaEventItem>) -> Vec<Vec<AgendaEventItem>> {
    const LINE: f32 = 320.0;
    const GAP: f32 = 6.0;
    let mut rows: Vec<Vec<AgendaEventItem>> = Vec::new();
    let mut used = 0.0f32;
    for chip in chips {
        let width = (text_width(&chip.title) + 28.0).min(LINE);
        match rows.last_mut() {
            Some(row) if used + GAP + width <= LINE => {
                used += GAP + width;
                row.push(chip);
            }
            _ => {
                used = width;
                rows.push(vec![chip]);
            }
        }
    }
    rows
}

fn openable_link(event: &CalendarOccurrence) -> Option<&str> {
    if event.source_id.starts_with("ics:") {
        return None;
    }
    event
        .web_link
        .as_deref()
        .filter(|link| lightcal::updater::is_allowed_event_link(link))
}

/// The widest of `labels` when drawn, with ASCII digits normalized to `0` so a narrower
/// digit (`1`) never wins a tie and clips another row's time, or "" without any.
fn widest_time_ruler<'a>(labels: impl Iterator<Item = &'a str>) -> String {
    let widest = labels
        .max_by(|a, b| text_width(a).total_cmp(&text_width(b)))
        .unwrap_or_default();
    widest
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect()
}

/// Minutes after midnight of a local instant.
fn minute_of_day(minutes: i64) -> u16 {
    let (_, hour, minute) = split_local_minutes(minutes);
    hour as u16 * 60 + minute as u16
}

/// "10:00–11:00", "10:00–11:00 AM", "All day", or the provider start label for older
/// cached data.
fn time_range(locale: LocaleCode, format: TimeFormat, event: &CalendarOccurrence) -> String {
    if event.is_all_day {
        return catalog(locale).agenda_all_day.to_string();
    }
    match event.timed_span() {
        Some((start, end)) if end > start => format_clock_range(
            locale,
            format,
            minute_of_day(start),
            end_minute(event, end),
            end - start,
        ),
        Some((start, _)) => format_clock(locale, format, minute_of_day(start)),
        // Providers label the start as 24-hour "HH:MM".
        None => parse_start(locale, TimeFormat::H24, &event.time_label).map_or_else(
            || event.time_label.clone(),
            |start| format_clock(locale, format, start),
        ),
    }
}

/// The end minute; a local event running to midnight ends at `24:00` on its own date
/// (ADR 0017), never `00:00` of the next day.
fn end_minute(event: &CalendarOccurrence, end: i64) -> u16 {
    let midnight_after = local_minutes(event.start_date.add_days(1), 0);
    if event.source_id == lightcal::local_events::SOURCE_ID && end == midnight_after {
        lightcal::local_events::END_OF_DAY
    } else {
        minute_of_day(end)
    }
}

/// "10:00–11:00 · 1 h" for timed events, "All day" otherwise.
fn detail_time(locale: LocaleCode, format: TimeFormat, event: &CalendarOccurrence) -> String {
    match event.timed_span() {
        Some((start, end)) if end > start => format!(
            "{} · {}",
            time_range(locale, format, event),
            format_duration(locale, end - start)
        ),
        _ => time_range(locale, format, event),
    }
}

/// Updates the rows already shown when they are the same rows (`same_row` pairwise), so
/// Slint keeps each row and its transitions (an opening details panel, Copy → Copied)
/// instead of rebuilding them on every sync. Different rows, such as another day's
/// events, get a new model, so no transition plays between unrelated rows.
fn update_rows_in_place<T: Clone + PartialEq + 'static>(
    shown: &ModelRc<T>,
    rows: Vec<T>,
    same_row: impl Fn(&T, &T) -> bool,
    publish: impl FnOnce(ModelRc<T>),
) {
    if let Some(model) = shown.as_any().downcast_ref::<VecModel<T>>() {
        let same = model.row_count() == rows.len()
            && rows.iter().enumerate().all(|(index, row)| {
                model
                    .row_data(index)
                    .is_some_and(|shown| same_row(&shown, row))
            });
        if same {
            for (index, row) in rows.into_iter().enumerate() {
                if model.row_data(index).as_ref() != Some(&row) {
                    model.set_row_data(index, row);
                }
            }
            return;
        }
    }
    publish(ModelRc::new(VecModel::from(rows)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_stay_in_place_only_when_they_are_the_same_rows() {
        let shown = ModelRc::new(VecModel::from(vec![(1, "a"), (2, "b")]));
        let same_key = |a: &(i32, &str), b: &(i32, &str)| a.0 == b.0;
        // Same events, new data (Copy → Copied): updated in place.
        let mut published = false;
        update_rows_in_place(&shown, vec![(1, "a"), (2, "B")], same_key, |_| {
            published = true
        });
        assert!(!published);
        assert_eq!(shown.row_data(1), Some((2, "B")));
        // Another day's events, same count: a new model, so no transition plays.
        update_rows_in_place(&shown, vec![(3, "c"), (4, "d")], same_key, |_| {
            published = true
        });
        assert!(published);
        assert_eq!(shown.row_data(0), Some((1, "a")));
    }

    #[test]
    fn adjacent_shaded_columns_merge_into_one_band() {
        let bands = shaded_bands(&[true, false, false, false, false, true, true]);
        let spans: Vec<_> = bands.iter().map(|b| (b.start, b.span)).collect();
        assert_eq!(spans, [(0, 1), (5, 2)]);
        assert!(shaded_bands(&[false; 7]).is_empty());
    }

    #[test]
    fn ics_and_unknown_links_are_never_openable() {
        let mut event = CalendarOccurrence {
            source_id: "google:primary".into(),
            web_link: Some("https://www.google.com/calendar/event?eid=1".into()),
            ..Default::default()
        };
        assert!(openable_link(&event).is_some());
        event.source_id = "ics:feed".into();
        assert!(openable_link(&event).is_none());
        event.source_id = "graph:a".into();
        event.web_link = Some("https://example.org/owa/".into());
        assert!(openable_link(&event).is_none());
    }

    #[test]
    fn a_local_event_running_to_midnight_ends_at_24_00() {
        let date = LocalDate::new(2026, 11, 12).unwrap();
        let local = lightcal::local_events::LocalEvent::validated(
            "local:late".into(),
            "Late",
            date,
            lightcal::local_events::Timing::Timed {
                start: 23 * 60,
                end: lightcal::local_events::END_OF_DAY,
            },
            None,
            None,
        )
        .unwrap()
        .to_occurrence();
        assert_eq!(
            time_range(LocaleCode::En, TimeFormat::H24, &local),
            "23:00–24:00"
        );
        let local_copy = local.clone();
        // Provider events keep their existing label.
        let provider = CalendarOccurrence {
            source_id: "google:primary".into(),
            ..local
        };
        assert_eq!(
            time_range(LocaleCode::En, TimeFormat::H24, &provider),
            "23:00–00:00"
        );
        // The 12-hour clock names both midnights alike.
        for event in [&provider, &local_copy] {
            assert_eq!(
                time_range(LocaleCode::En, TimeFormat::H12, event),
                "11:00\u{a0}PM–12:00\u{a0}AM"
            );
        }
        // Older cached data has only the provider's start label.
        let cached = CalendarOccurrence {
            time_label: "14:30".into(),
            ..Default::default()
        };
        assert_eq!(
            time_range(LocaleCode::En, TimeFormat::H12, &cached),
            "2:30\u{a0}PM"
        );
    }

    #[test]
    fn the_time_column_fits_the_widest_label_not_the_one_with_most_characters() {
        // Same character count, but two Han markers are wider than one.
        let labels = ["午前9:00–午後1:00", "午後10:00–11:00"];
        assert_eq!(labels[0].chars().count(), labels[1].chars().count());
        assert_eq!(widest_time_ruler(labels.into_iter()), "午前0:00–午後0:00");
        assert_eq!(
            widest_time_ruler(labels.into_iter().rev()),
            "午前0:00–午後0:00"
        );
        // On a tie, normalizing digits prevents a narrow `1` from shrinking the ruler.
        assert_eq!(
            widest_time_ruler(["8:30 AM–9:45 PM", "1:11 AM–1:11 PM"].into_iter()),
            "0:00 AM–0:00 PM"
        );
        assert_eq!(widest_time_ruler(std::iter::empty()), "");
    }

    #[test]
    fn cyrillic_and_accented_latin_chips_stay_on_one_row_while_wide_cjk_wraps() {
        let chip = |title: &str| AgendaEventItem {
            title: title.into(),
            ..Default::default()
        };
        let cyrillic = wrap_chips(vec![chip("Отпуск и отдых"), chip("День рождения")]);
        assert_eq!(cyrillic.len(), 1);
        let cjk = wrap_chips(vec![
            chip("ゴールデンウィーク特別休暇期間"),
            chip("年末年始休業のお知らせと予定"),
        ]);
        assert_eq!(cjk.len(), 2);
        assert!(is_wide_glyph('☕') && is_wide_glyph('⭐') && is_wide_glyph('✅'));
        assert!(!is_wide_glyph('Ж') && !is_wide_glyph('é'));
        // Text-style symbols stay narrow; the emoji selector widens them.
        assert!(!is_wide_glyph('✓') && !is_wide_glyph('★') && !is_wide_glyph('✈'));
        assert_eq!(text_width("✈"), NARROW_GLYPH);
        assert_eq!(text_width("✈\u{FE0F}"), WIDE_GLYPH);
        // A selector after an emoji that is already wide, a skin tone, and a joined
        // sequence each still count as one wide glyph.
        assert_eq!(text_width("⭐\u{FE0F}"), WIDE_GLYPH);
        assert_eq!(text_width("👍\u{1F3FD}"), WIDE_GLYPH);
        assert_eq!(text_width("👨\u{200D}👩\u{200D}👧"), WIDE_GLYPH);
        assert_eq!(text_width("a\u{FE0F}b"), WIDE_GLYPH + NARROW_GLYPH);
        // Combining marks add nothing: decomposed "é" is one letter, "1️⃣" one emoji.
        assert_eq!(text_width("e\u{0301}"), text_width("é"));
        assert_eq!(text_width("1\u{FE0F}\u{20E3}"), WIDE_GLYPH);
    }
}
