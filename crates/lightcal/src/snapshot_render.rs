//! Headless UI snapshot rendering pipeline for design system and visual regression validation.

use crate::{AppController, AppWindow};
use crate::{ShortcutManager, StartupManager};
use calendar_core::{CalendarOccurrence, CalendarState, LocalDate, Weekday};
use lightcal::platform::windows::{render_squircle_icon_generic, render_squircle_icon_rgba_64};
use lightcal::platform::ProviderSnapshot;
use lightcal::preferences::{
    DateSize, LocaleCode, Preferences, PreferencesStore, ThemePreference, TimeFormat, TrayIconMode,
};
use lightcal::snapshot::{
    record_snapshot_rendered, snapshot_matches_filter, write_rgba_png, HeadlessPlatform,
};
use lightcal::updater::UpdateCheckState;
use slint::ComponentHandle;
use slint::Model;
use std::env;
use std::path::Path;

pub fn render_snapshots_to_dir(out_dir: &Path) -> std::io::Result<()> {
    let platform = HeadlessPlatform::new();
    let window_handle = platform.window.clone();
    let _ = slint::platform::set_platform(Box::new(platform));

    let anchor = LocalDate::new(2026, 10, 29).unwrap();
    let temp_dir = env::temp_dir().join("lightcal-snapshots-prefs");
    let store = PreferencesStore::new(temp_dir.clone());
    let mut prefs = Preferences::default();
    prefs.selected_calendar_ids.insert("win-work".to_string());
    prefs
        .selected_calendar_ids
        .insert("win-personal".to_string());
    prefs
        .selected_calendar_ids
        .insert("win-holidays".to_string());

    let mut cal_state = CalendarState::new(anchor, prefs.first_weekday, prefs.gray_weekdays());
    cal_state.select_date(anchor.add_days(1)); // Friday, Oct 30 selected; Oct 29 is Today
    let mut provider = ProviderSnapshot::synthetic(anchor);
    if let Some(occ) = provider
        .occurrences
        .iter_mut()
        .find(|o| o.event_id == "syn-8")
    {
        occ.start_date = anchor.add_days(1);
        occ.end_date_exclusive = anchor.add_days(2);
        occ.title = "Founder summit prep".to_string();
        occ.time_label = "All day".to_string();
    }
    let startup_mgr = StartupManager::from_env(&temp_dir);
    let shortcut_mgr = ShortcutManager::new();

    let ui = AppWindow::new().expect("Failed to create headless AppWindow");
    crate::apply_system_font(&ui, LocaleCode::En);
    ui.show().expect("Failed to show headless AppWindow");

    let mut ctrl = AppController {
        store,
        prefs,
        cal_state,
        provider: provider.clone(),
        remote: provider,
        // Snapshots never open the real local events file.
        local: lightcal::local_events::LocalEvents::in_memory(Vec::new()),
        local_writer: None,
        editor: None,
        editor_panel: None,
        local_save_error: None,
        start_over: Default::default(),
        demo_shown: Default::default(),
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
        shortcut_error: String::new(),
        startup_error: String::new(),
        conflicting_shortcut: None,
        update_state: UpdateCheckState::Idle,
        settings_open: false,
        settings_tab: 0,
        #[cfg(windows)]
        tray_icon: None,
        #[cfg(windows)]
        tray_menu: crate::TrayMenuItems::new(LocaleCode::En),
        calendars_access_denied: false,
        calendars_is_empty: false,
        add_account_open: false,
        ics_dialog_open: false,
        sign_in_cancelled: false,
        active_sign_in: crate::ActiveSignIn::None,
        held_account: None,
        storage_issue: None,
        decrypt_failures_in_process: 0,
        storage_start_over: Default::default(),
        pending_legacy_confirms: Vec::new(),
        pending_legacy_add_choice: None,
        ics_feed_errors: Default::default(),
        thanks_store: None,
        agenda: Default::default(),
        last_refreshed: None,
        // Snapshots are never on screen, so headers render settled.
        on_screen: || false,
        animation_effects: || false,
    };

    let helper = HeadlessPlatform {
        window: window_handle,
    };

    // 1. Compact Dark (376×456)
    ctrl.prefs.theme = ThemePreference::Dark;
    ctrl.settings_open = false;
    ctrl.sync_to_ui(&ui);
    helper.render_to_png(&out_dir.join("01-compact-dark.png"), 376, 456)?;

    // 2. Compact Light (376×456)
    ctrl.prefs.theme = ThemePreference::Light;
    ctrl.sync_to_ui(&ui);
    helper.render_to_png(&out_dir.join("02-compact-light.png"), 376, 456)?;

    render_settings_snapshots(&mut ctrl, &ui, &helper, out_dir)?;

    // 10..13. Rendered 64×64 Taskbar / Tray Icons
    let write_icon = |name: &str, render: fn() -> Vec<u8>| -> std::io::Result<()> {
        let path = out_dir.join(name);
        if snapshot_matches_filter(&path) {
            write_rgba_png(&path, 64, 64, &render())?;
            record_snapshot_rendered();
        }
        Ok(())
    };
    write_icon("10-icon-colored-weekday-64.png", || {
        render_squircle_icon_rgba_64(
            TrayIconMode::WeekdayAndDate,
            false,
            29,
            Weekday::Thursday,
            (22, 1),
            true,
        )
    })?;
    write_icon("11-icon-mono-weekday-dark-64.png", || {
        render_squircle_icon_rgba_64(
            TrayIconMode::WeekdayAndDate,
            true,
            29,
            Weekday::Thursday,
            (22, 1),
            true,
        )
    })?;
    write_icon("12-icon-mono-weekday-light-64.png", || {
        render_squircle_icon_rgba_64(
            TrayIconMode::WeekdayAndDate,
            true,
            29,
            Weekday::Thursday,
            (22, 1),
            false,
        )
    })?;
    write_icon("13-icon-colored-time-64.png", || {
        render_squircle_icon_rgba_64(
            TrayIconMode::TimeAndDate,
            false,
            29,
            Weekday::Thursday,
            (22, 1),
            true,
        )
    })?;

    write_icon("13-icon-colored-time-12h-64.png", || {
        render_squircle_icon_generic(
            64,
            TrayIconMode::TimeAndDate,
            false,
            29,
            Weekday::Thursday,
            (22, 1),
            TimeFormat::H12,
            true,
        )
    })?;

    // November 2026 events matching Penpot NOVEMBER_2026
    let nov = |day: u8| LocalDate::new(2026, 11, day).unwrap();
    let nov_occurrences = vec![
        CalendarOccurrence {
            source_id: "win-work".to_string(),
            event_id: "nov-2".to_string(),
            color_hex: "#008573".to_string(),
            start_date: nov(2),
            end_date_exclusive: nov(3),
            is_all_day: false,
            title: "Sprint planning".to_string(),
            time_label: "10:00".to_string(),
            ..Default::default()
        },
        CalendarOccurrence {
            source_id: "win-work".to_string(),
            event_id: "nov-4".to_string(),
            color_hex: "#008573".to_string(),
            start_date: nov(4),
            end_date_exclusive: nov(5),
            is_all_day: false,
            title: "Tech sync".to_string(),
            time_label: "14:00".to_string(),
            ..Default::default()
        },
        CalendarOccurrence {
            source_id: "win-personal".to_string(),
            event_id: "nov-6".to_string(),
            color_hex: "#F59E0B".to_string(),
            start_date: nov(6),
            end_date_exclusive: nov(7),
            is_all_day: false,
            title: "Gym session".to_string(),
            time_label: "18:00".to_string(),
            ..Default::default()
        },
        CalendarOccurrence {
            source_id: "win-work".to_string(),
            event_id: "nov-10".to_string(),
            color_hex: "#008573".to_string(),
            start_date: nov(10),
            end_date_exclusive: nov(11),
            is_all_day: false,
            title: "Design review".to_string(),
            time_label: "11:00".to_string(),
            ..Default::default()
        },
        CalendarOccurrence {
            source_id: "win-holidays".to_string(),
            event_id: "nov-11".to_string(),
            color_hex: "#10B981".to_string(),
            start_date: nov(11),
            end_date_exclusive: nov(12),
            is_all_day: true,
            title: "Veterans Day".to_string(),
            time_label: "All day".to_string(),
            ..Default::default()
        },
        CalendarOccurrence {
            source_id: "win-work".to_string(),
            event_id: "nov-12-w".to_string(),
            color_hex: "#008573".to_string(),
            start_date: nov(12),
            end_date_exclusive: nov(13),
            is_all_day: false,
            title: "Q4 roadmap review".to_string(),
            time_label: "09:30".to_string(),
            ..Default::default()
        },
        CalendarOccurrence {
            source_id: "win-personal".to_string(),
            event_id: "nov-12-p".to_string(),
            color_hex: "#F59E0B".to_string(),
            start_date: nov(12),
            end_date_exclusive: nov(13),
            is_all_day: false,
            title: "Dinner with Alex".to_string(),
            time_label: "18:00".to_string(),
            ..Default::default()
        },
        CalendarOccurrence {
            source_id: "win-work".to_string(),
            event_id: "nov-18".to_string(),
            color_hex: "#008573".to_string(),
            start_date: nov(18),
            end_date_exclusive: nov(19),
            is_all_day: false,
            title: "Backend sync".to_string(),
            time_label: "15:00".to_string(),
            ..Default::default()
        },
        CalendarOccurrence {
            source_id: "win-work".to_string(),
            event_id: "nov-20".to_string(),
            color_hex: "#008573".to_string(),
            start_date: nov(20),
            end_date_exclusive: nov(21),
            is_all_day: false,
            title: "Release cutoff".to_string(),
            time_label: "17:00".to_string(),
            ..Default::default()
        },
        CalendarOccurrence {
            source_id: "win-personal".to_string(),
            event_id: "nov-24".to_string(),
            color_hex: "#F59E0B".to_string(),
            start_date: nov(24),
            end_date_exclusive: nov(25),
            is_all_day: false,
            title: "Dentist follow-up".to_string(),
            time_label: "16:00".to_string(),
            ..Default::default()
        },
        CalendarOccurrence {
            source_id: "win-holidays".to_string(),
            event_id: "nov-26".to_string(),
            color_hex: "#10B981".to_string(),
            start_date: nov(26),
            end_date_exclusive: nov(27),
            is_all_day: true,
            title: "Thanksgiving".to_string(),
            time_label: "All day".to_string(),
            ..Default::default()
        },
        CalendarOccurrence {
            source_id: "win-work".to_string(),
            event_id: "nov-30".to_string(),
            color_hex: "#008573".to_string(),
            start_date: nov(30),
            end_date_exclusive: LocalDate::new(2026, 12, 1).unwrap(),
            is_all_day: false,
            title: "Monthly wrap-up".to_string(),
            time_label: "16:30".to_string(),
            ..Default::default()
        },
    ];
    ctrl.provider.occurrences.extend(nov_occurrences);

    // 14. Compact Dark Next Month (Nov 2026, 376×456)
    ctrl.prefs.set_locale(LocaleCode::En);
    ctrl.prefs.theme = ThemePreference::Dark;
    ctrl.settings_open = false;
    ctrl.cal_state.navigate_months(1);
    ctrl.cal_state
        .select_date(LocalDate::new(2026, 11, 12).unwrap());
    ctrl.sync_to_ui(&ui);
    helper.render_to_png(&out_dir.join("14-compact-dark-next-month.png"), 376, 456)?;

    // 15. Compact Light Next Month (Nov 2026, 376×456)
    ctrl.prefs.theme = ThemePreference::Light;
    ctrl.sync_to_ui(&ui);
    helper.render_to_png(&out_dir.join("15-compact-light-next-month.png"), 376, 456)?;

    // Reset back to October 2026
    ctrl.cal_state.navigate_months(-1);
    ctrl.cal_state.select_date(anchor.add_days(1));

    // 16. Compact Dark in Russian (376×456)
    ctrl.prefs.set_locale(LocaleCode::Ru);
    ctrl.prefs.theme = ThemePreference::Dark;
    if let Some(occ) = ctrl
        .provider
        .occurrences
        .iter_mut()
        .find(|o| o.event_id == "syn-6")
    {
        occ.title = "Архитектурный синк".to_string();
    }
    if let Some(occ) = ctrl
        .provider
        .occurrences
        .iter_mut()
        .find(|o| o.event_id == "syn-7")
    {
        occ.title = "Визит к стоматологу".to_string();
    }
    if let Some(src) = ctrl
        .provider
        .sources
        .iter_mut()
        .find(|s| s.id == "win-work")
    {
        src.name = "Работа".to_string();
    }
    if let Some(src) = ctrl
        .provider
        .sources
        .iter_mut()
        .find(|s| s.id == "win-personal")
    {
        src.name = "Личное".to_string();
    }
    ctrl.sync_to_ui(&ui);
    helper.render_to_png(&out_dir.join("16-compact-ru-dark.png"), 376, 456)?;

    // 17. Compact Dark in Japanese (376×456)
    ctrl.prefs.set_locale(LocaleCode::Ja);
    if let Some(occ) = ctrl
        .provider
        .occurrences
        .iter_mut()
        .find(|o| o.event_id == "syn-6")
    {
        occ.title = "設計レビュー".to_string();
    }
    if let Some(occ) = ctrl
        .provider
        .occurrences
        .iter_mut()
        .find(|o| o.event_id == "syn-7")
    {
        occ.title = "歯科定期検診".to_string();
    }
    if let Some(src) = ctrl
        .provider
        .sources
        .iter_mut()
        .find(|s| s.id == "win-work")
    {
        src.name = "仕事".to_string();
    }
    if let Some(src) = ctrl
        .provider
        .sources
        .iter_mut()
        .find(|s| s.id == "win-personal")
    {
        src.name = "個人".to_string();
    }
    ctrl.sync_to_ui(&ui);
    helper.render_to_png(&out_dir.join("17-compact-ja-dark.png"), 376, 456)?;

    // 18. Compact Light in Spanish (376×456)
    ctrl.prefs.set_locale(LocaleCode::Es);
    ctrl.prefs.theme = ThemePreference::Light;
    if let Some(occ) = ctrl
        .provider
        .occurrences
        .iter_mut()
        .find(|o| o.event_id == "syn-6")
    {
        occ.title = "Revisión de arquitectura".to_string();
    }
    if let Some(occ) = ctrl
        .provider
        .occurrences
        .iter_mut()
        .find(|o| o.event_id == "syn-7")
    {
        occ.title = "Consulta dental".to_string();
    }
    if let Some(src) = ctrl
        .provider
        .sources
        .iter_mut()
        .find(|s| s.id == "win-work")
    {
        src.name = "Trabajo".to_string();
    }
    if let Some(src) = ctrl
        .provider
        .sources
        .iter_mut()
        .find(|s| s.id == "win-personal")
    {
        src.name = "Personal".to_string();
    }
    ctrl.sync_to_ui(&ui);
    helper.render_to_png(&out_dir.join("18-compact-es-light.png"), 376, 456)?;

    // Regression evidence: all three settings modes use the actual shell renderer.
    ctrl.prefs.set_locale(LocaleCode::Ru);
    ctrl.settings_open = true;
    ctrl.settings_tab = 0;
    ctrl.cal_state
        .update_today(LocalDate::new(2026, 10, 30).unwrap());
    for theme in [ThemePreference::Light, ThemePreference::Dark] {
        ctrl.prefs.theme = theme;
        ctrl.prefs.tray_icon_monochrome = false;
        ctrl.sync_to_ui(&ui);
        helper.render_to_png(
            &out_dir.join(format!("19-calendar-settings-{}.png", theme.as_str())),
            476,
            456,
        )?;
        ctrl.prefs.tray_icon_monochrome = true;
        ctrl.sync_to_ui(&ui);
        helper.render_to_png(
            &out_dir.join(format!("19-calendar-settings-{}-mono.png", theme.as_str())),
            476,
            456,
        )?;
    }

    ctrl.settings_open = true;
    ctrl.settings_tab = 1;
    let account_sources = ctrl.provider.sources.clone();
    ctrl.prefs.set_locale(LocaleCode::Ru);
    ctrl.prefs.microsoft_client_id = "00000000-0000-0000-0000-000000000000".into();
    for theme in [ThemePreference::Light, ThemePreference::Dark] {
        ctrl.prefs.theme = theme;
        for (name, state) in [
            (
                "signed-out",
                lightcal::calendars::account::MicrosoftAccountState::Disconnected,
            ),
            (
                "connecting",
                lightcal::calendars::account::MicrosoftAccountState::Connecting,
            ),
            (
                "connected",
                lightcal::calendars::account::MicrosoftAccountState::Connected {
                    label: Some("demo@example.invalid".into()),
                },
            ),
            (
                "reauth",
                lightcal::calendars::account::MicrosoftAccountState::NeedsSignIn,
            ),
        ] {
            let connected = matches!(
                state,
                lightcal::calendars::account::MicrosoftAccountState::Connected { .. }
            );
            ctrl.provider.sources = if connected {
                account_sources
                    .iter()
                    .enumerate()
                    .map(|(i, source)| {
                        let mut source = source.clone();
                        source.id = format!("graph:legacy:fixture-{i}");
                        source.account_label = "Outlook".into();
                        source
                    })
                    .collect()
            } else {
                Vec::new()
            };
            ctrl.calendars_is_empty = !connected;
            ctrl.calendars_access_denied = false;
            ctrl.accounts = if matches!(
                state,
                lightcal::calendars::account::AccountState::Disconnected
            ) {
                Vec::new()
            } else {
                vec![crate::accounts_ui::AccountEntry {
                    provider: lightcal::secure_store::RefreshProvider::Microsoft,
                    key: "legacy".into(),
                    account_id: Some("ms-fixture".into()),
                    label: match &state {
                        lightcal::calendars::account::AccountState::Connected { label } => {
                            label.clone()
                        }
                        _ => None,
                    },
                    state,
                    error: String::new(),
                    skipped: 0,
                    client_id: None,
                    client_secret: None,
                    inline_notice: None,
                    prune_missing_once: false,
                }]
            };
            ctrl.connection_busy = name == "connecting";
            ctrl.sync_to_ui(&ui);
            assert_eq!(
                ui.get_can_disconnect_microsoft(),
                matches!(name, "connected" | "reauth")
            );
            assert_eq!(
                ui.get_can_connect_microsoft(),
                matches!(name, "signed-out" | "reauth")
            );
            helper.render_to_png(
                &out_dir.join(format!("20-account-{}-{name}.png", theme.as_str())),
                476,
                456,
            )?;
        }
    }
    // Permission recovery must coexist with readable calendars from other providers.
    ctrl.settings_open = true;
    ctrl.settings_tab = 1;
    ctrl.connection_busy = false;
    ctrl.provider_loading = false;
    ctrl.prefs.windows_calendars_enabled = true;
    for theme in [ThemePreference::Light, ThemePreference::Dark] {
        ctrl.prefs.theme = theme;
        for partial in [false, true] {
            ctrl.provider = ProviderSnapshot::synthetic(anchor);
            ctrl.provider.status = lightcal::platform::ProviderStatus::AccessDenied;
            ctrl.provider.occurrences.clear();
            if partial {
                for (i, source) in ctrl.provider.sources.iter_mut().enumerate() {
                    source.id = format!("graph:legacy:permission-fixture-{i}");
                    source.account_label = "Outlook".into();
                }
                ctrl.accounts = vec![crate::accounts_ui::AccountEntry {
                    provider: lightcal::secure_store::RefreshProvider::Microsoft,
                    key: "legacy".into(),
                    account_id: Some("ms-fixture".into()),
                    label: Some("demo@example.invalid".into()),
                    state: lightcal::calendars::account::AccountState::Connected {
                        label: Some("demo@example.invalid".into()),
                    },
                    error: String::new(),
                    skipped: 0,
                    client_id: None,
                    client_secret: None,
                    inline_notice: None,
                    prune_missing_once: false,
                }];
            } else {
                ctrl.provider.sources.clear();
                ctrl.accounts.clear();
            }
            ctrl.calendars_access_denied = true;
            ctrl.calendars_is_empty = !partial;
            ctrl.sync_to_ui(&ui);
            assert!(ui.get_calendars_access_denied());
            let listed_sources = ui
                .get_account_cards()
                .iter()
                .map(|card| card.sources.row_count())
                .sum::<usize>();
            assert_eq!(listed_sources > 0, partial);
            helper.render_to_png(
                &out_dir.join(format!(
                    "21-permission-{}-{}.png",
                    theme.as_str(),
                    if partial { "partial" } else { "denied" }
                )),
                476,
                456,
            )?;
        }
    }
    render_calendar_boards(&mut ctrl, &ui, &helper, out_dir)?;
    render_local_event_boards(&mut ctrl, &ui, &helper, out_dir)?;
    drop(ctrl);
    drop(ui);
    render_thanks_boards(&helper, out_dir)?;
    let _ = std::fs::remove_dir_all(&temp_dir);
    Ok(())
}

/// One-time Thank-You & Quick-Share dialog across themes, locales, and Copied state.
fn render_thanks_boards(helper: &HeadlessPlatform, out_dir: &Path) -> std::io::Result<()> {
    let boards = [
        ("thanks-light.png", LocaleCode::En, false, false),
        ("thanks-dark.png", LocaleCode::En, true, false),
        ("thanks-ru-light.png", LocaleCode::Ru, false, false),
        ("thanks-ru-dark.png", LocaleCode::Ru, true, false),
        ("thanks-de-light.png", LocaleCode::De, false, false),
        ("thanks-ja-dark.png", LocaleCode::Ja, true, false),
        ("thanks-copied-light.png", LocaleCode::En, false, true),
    ];
    if !boards
        .iter()
        .any(|(name, _, _, _)| snapshot_matches_filter(&out_dir.join(name)))
    {
        return Ok(());
    }
    let prompt = crate::ThanksPrompt::new().expect("Failed to create headless ThanksPrompt");
    prompt.global::<crate::Motion>().set_enabled(false);
    prompt.show().expect("Failed to show headless ThanksPrompt");
    for (name, locale, dark, copied) in boards {
        let path = out_dir.join(name);
        if !snapshot_matches_filter(&path) {
            continue;
        }
        let theme = prompt.global::<crate::Theme>();
        theme.set_dark(dark);
        let font = if cfg!(target_os = "macos") && locale == LocaleCode::Ja {
            "Hiragino Sans"
        } else {
            "IBM Plex Sans"
        };
        theme.set_font_family(font.into());
        crate::populate_thanks_prompt(&prompt, locale);
        prompt.set_link_copied(copied);
        helper.prepare_layout(444, 380);
        let h = (prompt.get_preferred_window_height().ceil() as u32).max(320);
        helper.render_to_png(&path, 444, h)?;
    }
    Ok(())
}

/// Sample month from the design canvas boards (design/canvas/Main.dc.html):
/// today is Sunday 1 November 2026 at 14:05 with Google calendars.
pub(crate) fn canvas_month() -> ProviderSnapshot {
    use calendar_core::{local_minutes, CalendarSource};
    let sources = [
        ("google:personal", "Personal", "#D9822B"),
        ("google:work", "Work", "#3B82C4"),
        ("google:family", "Family", "#2E9D5B"),
    ]
    .map(|(id, name, color)| CalendarSource {
        id: id.into(),
        name: name.into(),
        account_label: "Google Calendar".into(),
        color_hex: color.into(),
    });
    /// Month, day, start and end, title, source index, location.
    type CanvasEvent<'a> = (
        u8,
        u8,
        Option<(&'a str, &'a str)>,
        &'a str,
        usize,
        Option<&'a str>,
    );
    let events: &[CanvasEvent] = &[
        (10, 27, Some(("09:30", "09:45")), "Standup", 1, None),
        (10, 29, Some(("12:00", "13:00")), "Lunch with Leo", 0, None),
        (10, 30, Some(("09:30", "09:45")), "Standup", 1, None),
        (10, 30, Some(("16:00", "17:00")), "Retro", 1, None),
        (11, 1, None, "Book fair", 2, None),
        (
            11,
            1,
            Some(("10:00", "11:00")),
            "Coffee with Maya",
            0,
            Some("Café Lumen"),
        ),
        (
            11,
            1,
            Some(("13:30", "15:00")),
            "Weekend walk",
            2,
            Some("Riverside park"),
        ),
        (
            11,
            1,
            Some(("18:00", "19:30")),
            "Dinner at Ana’s",
            0,
            Some("Ana’s place"),
        ),
        (11, 3, Some(("09:30", "09:45")), "Standup", 1, None),
        (11, 4, Some(("08:40", "09:20")), "Dentist", 0, None),
        (11, 4, Some(("11:00", "12:00")), "Sprint planning", 1, None),
        (11, 6, None, "Release 0.3.1", 1, None),
        (11, 10, Some(("09:30", "09:45")), "Standup", 1, None),
        (
            11,
            13,
            Some(("15:00", "16:00")),
            "Design review",
            1,
            Some("Room 4 and video call"),
        ),
        (11, 17, Some(("09:30", "09:45")), "Standup", 1, None),
        (11, 17, Some(("14:00", "14:30")), "1:1 with Sam", 1, None),
        (11, 17, Some(("19:00", "20:00")), "Gym", 0, None),
        (11, 19, Some(("19:00", "20:00")), "Gym", 0, None),
        (11, 21, Some(("20:00", "22:30")), "Concert", 0, None),
        (11, 24, Some(("09:30", "09:45")), "Standup", 1, None),
        (11, 26, Some(("10:00", "11:00")), "Sprint review", 1, None),
        (11, 26, Some(("12:30", "13:30")), "Team lunch", 1, None),
        (11, 26, Some(("16:30", "17:00")), "School pickup", 2, None),
        (11, 26, Some(("19:00", "19:30")), "Call Mum", 0, None),
        (11, 28, None, "Hike", 2, None),
        (12, 1, Some(("09:30", "09:45")), "Standup", 1, None),
        (12, 3, Some(("18:00", "19:00")), "Book club", 0, None),
    ];
    let minutes = |raw: &str| {
        let (h, m) = raw.split_once(':').unwrap();
        h.parse::<u32>().unwrap() * 60 + m.parse::<u32>().unwrap()
    };
    let occurrences = events
        .iter()
        .enumerate()
        .map(|(i, &(month, day, time, title, source, location))| {
            let date = LocalDate::new(2026, month, day).unwrap();
            let span = time.map(|(start, end)| {
                (
                    local_minutes(date, minutes(start)),
                    local_minutes(date, minutes(end)),
                )
            });
            CalendarOccurrence {
                source_id: sources[source].id.clone(),
                event_id: format!("canvas-{i}"),
                color_hex: sources[source].color_hex.clone(),
                start_date: date,
                end_date_exclusive: date.add_days(1),
                is_all_day: time.is_none(),
                title: title.into(),
                time_label: time.map(|(start, _)| start.to_string()).unwrap_or_default(),
                start_minutes: span.map(|(start, _)| start),
                end_minutes: span.map(|(_, end)| end),
                location: location.map(String::from),
                web_link: Some(format!(
                    "https://www.google.com/calendar/event?eid=Y2FudmFzLXtp{i}"
                )),
                note: None,
            }
        })
        .collect();
    ProviderSnapshot {
        status: lightcal::platform::ProviderStatus::Available,
        sources: sources.to_vec(),
        occurrences,
    }
}

/// Local event states from the LocalCal board (ADR 0017): details with Edit and Delete,
/// the delete question, the editor (new, invalid, German) and the unavailable panel. The
/// events are the in-memory demo samples; nothing is written.
fn render_local_event_boards(
    ctrl: &mut AppController,
    ui: &AppWindow,
    helper: &HeadlessPlatform,
    out_dir: &Path,
) -> std::io::Result<()> {
    use crate::local_editor::EditorFields;
    use lightcal::local_events::{samples, LocalEvents, SOURCE_ID};
    let today = LocalDate::new(2026, 11, 1).unwrap();
    ctrl.local = LocalEvents::in_memory(samples(today));
    ctrl.set_remote_snapshot(canvas_month());
    ctrl.prefs.selected_calendar_ids = ctrl
        .provider
        .sources
        .iter()
        .map(|source| source.id.clone())
        .collect();
    ctrl.prefs.selected_calendar_ids.insert(SOURCE_ID.into());
    ctrl.settings_open = false;
    ctrl.cal_state =
        CalendarState::new(today, ctrl.prefs.first_weekday, ctrl.prefs.gray_weekdays());
    ctrl.agenda = Default::default();
    ctrl.agenda.now_override = Some(calendar_core::local_minutes(today, 14 * 60 + 5));
    ctrl.prefs.set_locale(LocaleCode::En);
    let shot = |ctrl: &AppController, name: &str| {
        ctrl.sync_to_ui(ui);
        helper.render_to_png(&out_dir.join(format!("local-{name}.png")), 376, 456)
    };

    // The Dentist sample is tomorrow: details, then its delete question.
    ctrl.cal_state.select_date(today.add_days(1));
    let key = ctrl.agenda_key_at(0);
    ctrl.toggle_agenda_event(&key);
    for theme in [ThemePreference::Light, ThemePreference::Dark] {
        ctrl.prefs.theme = theme;
        shot(ctrl, &format!("details-{}", theme.as_str()))?;
    }
    ctrl.prefs.theme = ThemePreference::Light;
    ctrl.ask_delete_event(&key);
    shot(ctrl, "confirm-light")?;
    ctrl.keep_event();
    ctrl.agenda.expanded = None;

    // A new event on an empty day, then the same editor with both errors.
    ctrl.cal_state
        .select_date(LocalDate::new(2026, 11, 12).unwrap());
    shot(ctrl, "empty-light")?;
    for theme in [ThemePreference::Light, ThemePreference::Dark] {
        ctrl.prefs.theme = theme;
        let fields = ctrl.open_new_editor().expect("editable");
        fields.write(ui);
        ui.set_editor_title("Team dinner".into());
        shot(ctrl, &format!("editor-new-{}", theme.as_str()))?;
        ctrl.cancel_editor();
    }
    ctrl.prefs.theme = ThemePreference::Light;
    let invalid = EditorFields {
        title: String::new(),
        start: "18:00".into(),
        end: "17:30".into(),
        ..EditorFields::blank(LocaleCode::En, TimeFormat::H24)
    };
    for locale in [LocaleCode::En, LocaleCode::De] {
        ctrl.prefs.set_locale(locale);
        ctrl.open_new_editor();
        invalid.write(ui);
        ctrl.save_editor(&invalid);
        shot(ctrl, &format!("editor-invalid-{}", locale.as_str()))?;
        ctrl.cancel_editor();
    }
    ctrl.prefs.set_locale(LocaleCode::En);

    // The same editor on the 12-hour clock, and its hint for a time without AM or PM.
    ctrl.prefs.time_format = TimeFormat::H12;
    for locale in LocaleCode::ALL {
        ctrl.prefs.set_locale(locale);
        let mut fields = ctrl.open_new_editor().expect("editable");
        fields.title = "Team dinner".into();
        fields.write(ui);
        shot(ctrl, &format!("editor-12h-{}", locale.as_str()))?;
        fields.start = "9:30".into();
        fields.write(ui);
        ctrl.save_editor(&fields);
        shot(ctrl, &format!("editor-12h-invalid-{}", locale.as_str()))?;
        ctrl.cancel_editor();
    }
    ctrl.prefs.time_format = TimeFormat::H24;
    ctrl.prefs.set_locale(LocaleCode::En);

    // Unavailable: the red strip, and the panel in place of the editor.
    ctrl.local = LocalEvents::from_loaded(lightcal::local_events::Loaded::unavailable(
        lightcal::local_events::Unavailable::Locked,
    ));
    ctrl.refresh_local_view();
    shot(ctrl, "unavailable-light")?;
    ctrl.open_new_editor();
    shot(ctrl, "panel-light")?;
    ctrl.close_editor_panel();

    // Settings › Accounts: the On this PC card above the demo accounts, and its notices.
    use lightcal::local_events::{Loaded, Notice, Unavailable};
    ctrl.set_remote_snapshot(ProviderSnapshot {
        status: lightcal::platform::ProviderStatus::NoCalendars,
        sources: Vec::new(),
        occurrences: Vec::new(),
    });
    ctrl.settings_open = true;
    ctrl.settings_tab = 1;
    let settings_shot = |ctrl: &AppController, name: &str| {
        ctrl.sync_to_ui(ui);
        helper.render_to_png(
            &out_dir.join(format!("local-settings-{name}.png")),
            476,
            456,
        )
    };
    ctrl.local = LocalEvents::in_memory(samples(today));
    settings_shot(ctrl, "accounts-light")?;
    let mut restored = Loaded::unavailable(Unavailable::Locked);
    restored.access = lightcal::local_events::Access::Editable;
    restored.events = samples(today);
    restored.notices = vec![Notice::RestoredBackup {
        damaged: Some(std::path::PathBuf::from(
            r"C:\Users\alex\AppData\Roaming\Lightcal\local-events.preserved-1793800000.json",
        )),
    }];
    ctrl.local = LocalEvents::from_loaded(restored);
    settings_shot(ctrl, "restored-light")?;
    ctrl.local = LocalEvents::in_memory(samples(today));
    ctrl.local_save_error = Some("Access is denied. (os error 5)".into());
    ctrl.prefs.theme = ThemePreference::Dark;
    settings_shot(ctrl, "retrying-dark")?;
    ctrl.local_save_error = None;
    ctrl.prefs.theme = ThemePreference::Light;
    ctrl.local = LocalEvents::from_loaded(Loaded::unavailable(Unavailable::Damaged {
        file: std::path::PathBuf::from(r"C:\Users\alex\AppData\Roaming\Lightcal\local-events.json"),
    }));
    settings_shot(ctrl, "damaged-light")?;
    ctrl.start_over = crate::local_editor::StartOver::Asking;
    settings_shot(ctrl, "start-over-light")?;
    ctrl.start_over = crate::local_editor::StartOver::Idle;
    ctrl.prefs.set_locale(LocaleCode::De);
    ctrl.local = LocalEvents::in_memory(samples(today));
    settings_shot(ctrl, "accounts-light-de")?;
    ctrl.prefs.set_locale(LocaleCode::En);
    ctrl.settings_open = false;
    ctrl.settings_tab = 0;

    ctrl.local = LocalEvents::in_memory(Vec::new());
    ctrl.refresh_local_view();
    Ok(())
}

/// Calendar popup states from the Main, CalendarDetail and CalendarDark boards.
fn render_calendar_boards(
    ctrl: &mut AppController,
    ui: &AppWindow,
    helper: &HeadlessPlatform,
    out_dir: &Path,
) -> std::io::Result<()> {
    let today = LocalDate::new(2026, 11, 1).unwrap();
    ctrl.provider = canvas_month();
    ctrl.prefs.selected_calendar_ids = ctrl
        .provider
        .sources
        .iter()
        .map(|source| source.id.clone())
        .collect();
    ctrl.prefs.show_week_numbers = true;
    ctrl.prefs.show_event_dots = true;
    ctrl.settings_open = false;
    ctrl.cal_state =
        CalendarState::new(today, ctrl.prefs.first_weekday, ctrl.prefs.gray_weekdays());
    ctrl.agenda = Default::default();
    ctrl.agenda.now_override = Some(calendar_core::local_minutes(today, 14 * 60 + 5));
    let shot = |ctrl: &AppController, name: &str| {
        ctrl.sync_to_ui(ui);
        helper.render_to_png(&out_dir.join(format!("calendar-{name}.png")), 376, 456)
    };

    ctrl.prefs.set_locale(LocaleCode::En);
    for theme in [ThemePreference::Light, ThemePreference::Dark] {
        ctrl.prefs.theme = theme;
        shot(ctrl, &format!("today-{}", theme.as_str()))?;
    }
    ctrl.prefs.theme = ThemePreference::Light;
    ctrl.prefs.show_week_numbers = false;
    shot(ctrl, "today-no-weeks-light")?;
    ctrl.prefs.show_week_numbers = true;

    // The 12-hour clock: shared and separate AM/PM markers in every language, and details.
    ctrl.prefs.time_format = TimeFormat::H12;
    let saved_occurrences = ctrl.provider.occurrences.clone();
    for locale in LocaleCode::ALL {
        ctrl.prefs.set_locale(locale);
        shot(ctrl, &format!("12h-{}-light", locale.as_str()))?;
        // A range over noon needs both markers, the widest case.
        for event in &mut ctrl.provider.occurrences {
            if event.start_date == today
                && event.start_minutes == Some(calendar_core::local_minutes(today, 600))
            {
                event.end_minutes = Some(calendar_core::local_minutes(today, 12 * 60 + 30));
            }
        }
        shot(ctrl, &format!("12h-noon-{}-light", locale.as_str()))?;
        ctrl.provider.occurrences.clone_from(&saved_occurrences);
    }
    ctrl.prefs.set_locale(LocaleCode::En);
    ctrl.prefs.theme = ThemePreference::Dark;
    let key = ctrl.agenda_key_at(1);
    ctrl.toggle_agenda_event(&key);
    shot(ctrl, "12h-detail-dark")?;
    ctrl.agenda.expanded = None;
    ctrl.prefs.theme = ThemePreference::Light;
    ctrl.prefs.time_format = TimeFormat::H24;

    // Any day can start the week: a Saturday-first grid.
    let first_weekday = ctrl.prefs.first_weekday;
    ctrl.prefs.first_weekday = Weekday::Saturday;
    ctrl.cal_state.first_weekday = Weekday::Saturday;
    shot(ctrl, "today-saturday-start-light")?;
    ctrl.prefs.first_weekday = first_weekday;
    ctrl.cal_state.first_weekday = first_weekday;

    // Koi pond behind the grid, at a fixed pond time so the boards are reproducible. At 260 s
    // the three koi are spread over the grid, which the README screenshot uses.
    ctrl.prefs
        .set_decoration(lightcal::preferences::CalendarDecoration::Koi);
    ui.set_koi_clock(260.0);
    for theme in [ThemePreference::Light, ThemePreference::Dark] {
        ctrl.prefs.theme = theme;
        shot(ctrl, &format!("koi-{}", theme.as_str()))?;
    }
    ctrl.prefs.theme = ThemePreference::Light;
    ctrl.prefs
        .set_decoration(lightcal::preferences::CalendarDecoration::None);

    // Winter Snow decoration (Dec 1 – Mar 1 inclusive), mutually exclusive with Koi.
    let winter_today = LocalDate::new(2026, 12, 9).unwrap();
    ctrl.cal_state.update_today(winter_today);
    ctrl.cal_state.return_to_today();
    ctrl.prefs
        .set_decoration(lightcal::preferences::CalendarDecoration::Garland);
    let garland_shot = |ctrl: &AppController, name: &str, height: u32| {
        ctrl.sync_to_ui(ui);
        ui.set_garland_twinkle(true);
        crate::set_decoration_clock(ui, 1.09, true);
        helper.render_to_png(&out_dir.join(format!("calendar-{name}.png")), 376, height)
    };
    for (size, suffix, height) in [
        (lightcal::preferences::DateSize::Standard, "", 456),
        (lightcal::preferences::DateSize::Large, "-large", 456),
        (lightcal::preferences::DateSize::Larger, "-larger", 468),
    ] {
        ctrl.prefs.date_size = size;
        for theme in [ThemePreference::Dark, ThemePreference::Light] {
            ctrl.prefs.theme = theme;
            garland_shot(ctrl, &format!("garland{suffix}-{}", theme.as_str()), height)?;
        }
    }
    ctrl.prefs.date_size = lightcal::preferences::DateSize::Standard;
    ctrl.prefs.show_week_numbers = false;
    ctrl.prefs.theme = ThemePreference::Dark;
    garland_shot(ctrl, "garland-no-weeks-dark", 456)?;
    ctrl.prefs.show_week_numbers = true;
    // Check header clearance with long German month + "Heute" pill while Snow is on.
    ctrl.prefs.set_locale(LocaleCode::De);
    ctrl.prefs.theme = ThemePreference::Light;
    ctrl.cal_state.navigate_months(1);
    garland_shot(ctrl, "garland-de-light", 456)?;
    ctrl.prefs.set_locale(LocaleCode::En);

    // Busy multi-event agenda over bottom snowdrifts + divider ledge snow (Nov 26 with 4 events + expanded details).
    ctrl.cal_state
        .select_date(LocalDate::new(2026, 11, 26).unwrap());
    let agenda_key = ctrl.agenda_key_at(0);
    ctrl.toggle_agenda_event(&agenda_key);
    for theme in [ThemePreference::Dark, ThemePreference::Light] {
        ctrl.prefs.theme = theme;
        garland_shot(ctrl, &format!("garland-agenda-{}", theme.as_str()), 456)?;
    }
    ctrl.agenda.expanded = None;

    ctrl.cal_state.update_today(today);
    ctrl.cal_state.return_to_today();
    ctrl.prefs
        .set_decoration(lightcal::preferences::CalendarDecoration::None);

    // Event details: Friday 13 November, Design review expanded.
    ctrl.cal_state
        .select_date(LocalDate::new(2026, 11, 13).unwrap());
    {
        let key = ctrl.agenda_key_at(0);
        ctrl.toggle_agenda_event(&key);
    }
    for theme in [ThemePreference::Light, ThemePreference::Dark] {
        ctrl.prefs.theme = theme;
        shot(ctrl, &format!("detail-{}", theme.as_str()))?;
    }
    ctrl.prefs.theme = ThemePreference::Light;
    {
        let key = ctrl.agenda_key_at(0);
        ctrl.copy_agenda_event(&key);
    }
    shot(ctrl, "detail-copied-light")?;
    ctrl.agenda.expanded = None;
    ctrl.agenda.copied = None;

    // Empty day with the Next link: Thursday 12 November.
    ctrl.cal_state
        .select_date(LocalDate::new(2026, 11, 12).unwrap());
    for theme in [ThemePreference::Dark, ThemePreference::Light] {
        ctrl.prefs.theme = theme;
        shot(ctrl, &format!("empty-{}", theme.as_str()))?;
    }

    // Away from today, the Today button returns.
    ctrl.cal_state.return_to_today();
    ctrl.cal_state.navigate_months(1);
    ctrl.prefs.theme = ThemePreference::Light;
    shot(ctrl, "december-light")?;
    ctrl.cal_state.return_to_today();

    // Longest header: September with the Today button, next to settings and hide-to-tray.
    ctrl.cal_state.navigate_months(-2);
    for locale in [LocaleCode::En, LocaleCode::Ru, LocaleCode::Es] {
        ctrl.prefs.set_locale(locale);
        shot(ctrl, &format!("september-header-{}-light", locale.as_str()))?;
    }
    ctrl.prefs.set_locale(LocaleCode::En);
    ctrl.cal_state.return_to_today();

    // Keyboard focus ring on the selected day after arrow-key navigation.
    ctrl.cal_state.move_selection_by_days(3);
    ui.set_calendar_keyboard_nav(true);
    shot(ctrl, "keyboard-focus-light")?;
    ui.set_calendar_keyboard_nav(false);
    ctrl.cal_state.return_to_today();

    // Expanded all-day chip on today.
    {
        let key = ctrl.agenda_key_at(0);
        ctrl.toggle_agenda_event(&key);
    }
    shot(ctrl, "chip-detail-light")?;
    ctrl.agenda.expanded = None;

    // Date size (DateSize boards): Large keeps 376 × 456, Larger is 376 × 468.
    for (size, theme) in [
        (DateSize::Large, ThemePreference::Light),
        (DateSize::Larger, ThemePreference::Light),
        (DateSize::Larger, ThemePreference::Dark),
    ] {
        ctrl.prefs.date_size = size;
        ctrl.prefs.theme = theme;
        ctrl.sync_to_ui(ui);
        helper.render_to_png(
            &out_dir.join(format!("calendar-{}-{}.png", size.as_str(), theme.as_str())),
            376,
            crate::calendar_height(ui) as u32,
        )?;
    }
    ctrl.prefs.date_size = DateSize::Standard;
    ctrl.prefs.theme = ThemePreference::Light;

    for (locale, theme) in [
        (LocaleCode::Ru, ThemePreference::Light),
        (LocaleCode::Ja, ThemePreference::Dark),
        (LocaleCode::Es, ThemePreference::Light),
        (LocaleCode::De, ThemePreference::Light),
        (LocaleCode::Fr, ThemePreference::Dark),
        (LocaleCode::PtBr, ThemePreference::Light),
        (LocaleCode::Uk, ThemePreference::Dark),
        (LocaleCode::ZhHans, ThemePreference::Light),
        (LocaleCode::Ko, ThemePreference::Dark),
    ] {
        ctrl.prefs.set_locale(locale);
        ctrl.prefs.theme = theme;
        ctrl.cal_state.return_to_today();
        shot(
            ctrl,
            &format!("today-{}-{}", locale.as_str(), theme.as_str()),
        )?;
        ctrl.cal_state
            .select_date(LocalDate::new(2026, 11, 13).unwrap());
        {
            let key = ctrl.agenda_key_at(0);
            ctrl.toggle_agenda_event(&key);
        }
        shot(
            ctrl,
            &format!("detail-{}-{}", locale.as_str(), theme.as_str()),
        )?;
        ctrl.agenda.expanded = None;
        ctrl.cal_state
            .select_date(LocalDate::new(2026, 11, 12).unwrap());
        shot(
            ctrl,
            &format!("empty-{}-{}", locale.as_str(), theme.as_str()),
        )?;
    }
    ctrl.prefs.set_locale(LocaleCode::En);
    Ok(())
}

/// Settings, Accounts states and About (ADR 0011), light and dark, plus ru/es/ja.
/// Files are named `settings-<area>-<state>-<theme>[-<locale>].png`.
fn render_settings_snapshots(
    ctrl: &mut AppController,
    ui: &AppWindow,
    helper: &HeadlessPlatform,
    out_dir: &Path,
) -> std::io::Result<()> {
    use calendar_core::CalendarSource;
    use lightcal::calendars::account::MicrosoftAccountState as Ms;
    use lightcal::platform::ProviderStatus;

    let base_provider = ctrl.provider.clone();
    let base_selection = ctrl.prefs.selected_calendar_ids.clone();
    let source = |id: &str, name: &str, color: &str| CalendarSource {
        id: id.to_string(),
        name: name.to_string(),
        account_label: String::new(),
        color_hex: color.to_string(),
    };
    let make_acc = |provider: lightcal::secure_store::RefreshProvider,
                    key: &str,
                    label: &str,
                    state: Ms,
                    error: &str| {
        crate::accounts_ui::AccountEntry {
            provider,
            key: key.to_string(),
            account_id: Some(format!("{key}-id")),
            label: (!label.is_empty()).then(|| label.to_string()),
            state,
            error: error.to_string(),
            skipped: 0,
            client_id: None,
            client_secret: None,
            inline_notice: None,
            prune_missing_once: false,
        }
    };
    let reset = |ctrl: &mut AppController| {
        ctrl.prefs.set_locale(LocaleCode::En);
        ctrl.settings_open = true;
        ctrl.provider = base_provider.clone();
        ctrl.provider.status = ProviderStatus::Available;
        ctrl.accounts.clear();
        ctrl.accounts_before_check = None;
        ctrl.card_expanded.clear();
        ctrl.storage_issue = None;
        ctrl.decrypt_failures_in_process = 0;
        ctrl.storage_start_over = Default::default();
        ctrl.pending_legacy_confirms.clear();
        ctrl.pending_legacy_add_choice = None;
        ctrl.ics_feed_errors.clear();
        ctrl.connection_busy = false;
        ctrl.connection_message.clear();
        ctrl.provider_loading = false;
        ctrl.sign_in_cancelled = false;
        ctrl.add_account_open = false;
        ctrl.ics_dialog_open = false;
        ctrl.active_sign_in = crate::ActiveSignIn::None;
        ctrl.calendars_access_denied = false;
        ctrl.calendars_is_empty = false;
        ctrl.prefs.windows_calendars_enabled = false;
        ctrl.shortcut_error.clear();
        ctrl.conflicting_shortcut = None;
        ctrl.prefs.global_shortcut = Some("Ctrl + Alt + C".into());
        ctrl.update_state = UpdateCheckState::Idle;
        ctrl.install_status.clear();
        ctrl.install_busy = false;
        ctrl.startup_warning.clear();
        ctrl.startup_error.clear();
        ui.set_snapshot_open_menu(0);
        ctrl.last_refreshed = Some(chrono::Local::now() - chrono::Duration::minutes(2));
    };
    // Connected Google (three calendars, two checked) and Outlook accounts.
    let connect = |ctrl: &mut AppController| {
        ctrl.provider.sources = vec![
            source("google:legacy:personal", "Personal", "#D9822B"),
            source("google:legacy:work", "Work", "#3B82C4"),
            source("google:legacy:holidays", "Public holidays", "#2E9D5B"),
        ];
        ctrl.prefs.selected_calendar_ids.clear();
        ctrl.prefs
            .selected_calendar_ids
            .insert("google:legacy:personal".into());
        ctrl.prefs
            .selected_calendar_ids
            .insert("google:legacy:work".into());
        ctrl.accounts = vec![make_acc(
            lightcal::secure_store::RefreshProvider::Google,
            "legacy",
            "alex@example.com",
            Ms::Connected {
                label: Some("alex@example.com".into()),
            },
            "",
        )];
    };
    let themes = [ThemePreference::Light, ThemePreference::Dark];
    let shot = |ctrl: &mut AppController, name: &str| -> std::io::Result<()> {
        for theme in themes {
            ctrl.prefs.theme = theme;
            ctrl.sync_to_ui(ui);
            helper.render_to_png(
                &out_dir.join(format!("settings-{name}-{}.png", theme.as_str())),
                476,
                456,
            )?;
        }
        Ok(())
    };

    // Tabs.
    reset(ctrl);
    connect(ctrl);
    ctrl.settings_tab = 0;
    shot(ctrl, "calendar")?;
    ui.set_snapshot_open_menu(1);
    shot(ctrl, "calendar-week-menu")?;
    // Saturday chosen, with the longest day names (Brazilian Portuguese).
    let first_weekday = ctrl.prefs.first_weekday;
    ctrl.prefs.first_weekday = Weekday::Saturday;
    ctrl.prefs.set_locale(LocaleCode::PtBr);
    shot(ctrl, "calendar-week-menu-saturday-pt-br")?;
    ctrl.prefs.set_locale(LocaleCode::En);
    ctrl.prefs.first_weekday = first_weekday;
    ui.set_snapshot_open_menu(0);
    ctrl.settings_tab = 1;
    shot(ctrl, "accounts-connected")?;
    ctrl.settings_tab = 2;
    shot(ctrl, "app")?;
    ctrl.prefs.tray_icon_monochrome = true;
    shot(ctrl, "app-mono")?;
    ctrl.prefs.tray_icon_monochrome = false;
    ui.set_snapshot_open_menu(2);
    shot(ctrl, "app-language-menu")?;
    ui.set_snapshot_open_menu(0);

    // Shortcut conflict: the previous shortcut stays.
    ctrl.shortcut_error =
        "Shortcut 'Ctrl + Alt + K' is in use by another application or reserved (error 1409)."
            .into();
    ctrl.conflicting_shortcut = Some("Ctrl + Alt + K".into());
    shot(ctrl, "app-shortcut-conflict")?;
    ctrl.shortcut_error.clear();
    ctrl.conflicting_shortcut = None;
    ctrl.prefs.global_shortcut = None;
    shot(ctrl, "app-shortcut-unset")?;
    ctrl.startup_error = "Could not update the Windows startup entry.".into();
    ctrl.startup_warning = "Preferences could not be read, so Lightcal restored the defaults. The damaged file was kept as preferences.json.corrupt.".into();
    shot(ctrl, "app-warnings")?;

    // Accounts states (States.dc.html).
    reset(ctrl);
    ctrl.settings_tab = 1;
    ctrl.provider.sources.clear();
    ctrl.calendars_is_empty = true;
    shot(ctrl, "accounts-first-run")?;

    ctrl.connection_busy = true;
    ctrl.active_sign_in = crate::ActiveSignIn::Add(lightcal::secure_store::RefreshProvider::Google);
    shot(ctrl, "accounts-signing-in")?;
    ctrl.connection_busy = false;

    ctrl.sign_in_cancelled = true;
    shot(ctrl, "accounts-sign-in-cancelled")?;
    ctrl.sign_in_cancelled = false;

    ctrl.connection_message = "Google sign-in isn’t available in this copy of Lightcal.".into();
    shot(ctrl, "accounts-connection-error")?;
    ctrl.connection_message.clear();

    ctrl.ics_dialog_open = true;
    ui.set_ics_source_url("https://calendar.example.com/private-8f3a/basic.ics".into());
    shot(ctrl, "accounts-ics")?;
    ctrl.connection_busy = true;
    shot(ctrl, "accounts-ics-checking")?;
    ctrl.connection_busy = false;
    ctrl.connection_message =
        "Use a direct HTTPS calendar address. Plain HTTP is not supported.".into();
    shot(ctrl, "accounts-ics-error")?;
    ui.set_ics_source_url("".into());
    ctrl.connection_message.clear();
    ctrl.ics_dialog_open = false;

    // Needs attention (expired Google) and offline (Outlook).
    reset(ctrl);
    ctrl.settings_tab = 1;
    ctrl.provider.sources = vec![source("graph:legacy:calendar", "Calendar", "#3B82C4")];
    ctrl.prefs.selected_calendar_ids.clear();
    ctrl.prefs
        .selected_calendar_ids
        .insert("graph:legacy:calendar".into());
    ctrl.accounts = vec![
        make_acc(
            lightcal::secure_store::RefreshProvider::Microsoft,
            "legacy",
            "alex@work.example",
            Ms::Unavailable {
                saved_credentials: true,
            },
            "",
        ),
        make_acc(
            lightcal::secure_store::RefreshProvider::Google,
            "legacy",
            "alex@example.com",
            Ms::NeedsSignIn,
            "",
        ),
    ];
    shot(ctrl, "accounts-attention-offline")?;
    ctrl.accounts = vec![
        make_acc(
            lightcal::secure_store::RefreshProvider::Microsoft,
            "legacy",
            "alex@work.example",
            Ms::NeedsSignIn,
            "",
        ),
        make_acc(
            lightcal::secure_store::RefreshProvider::Google,
            "legacy",
            "alex@example.com",
            Ms::Connected {
                label: Some("alex@example.com".into()),
            },
            "Network unavailable; try refreshing again",
        ),
    ];
    shot(ctrl, "accounts-outlook-expired-google-error")?;

    // Multi-account snapshots (ADR 0018 + Stage 0 design).
    reset(ctrl);
    ctrl.settings_tab = 1;
    ctrl.provider.sources = vec![
        source("graph:1111aaaa:work", "Work", "#0B6A9E"),
        source("graph:1111aaaa:sync", "Design Syncs", "#0F766E"),
        source("graph:2222bbbb:adv", "Advisory", "#0B6A9E"),
        source("google:3333cccc:clients", "Clients", "#3B82C4"),
        source("google:3333cccc:deadlines", "Deadlines", "#0F766E"),
        source("google:4444dddd:personal", "Personal", "#D9822B"),
        source("google:4444dddd:family", "Family", "#2E9D5B"),
    ];
    ctrl.prefs.selected_calendar_ids.clear();
    for id in [
        "graph:1111aaaa:work",
        "graph:1111aaaa:sync",
        "graph:2222bbbb:adv",
        "google:3333cccc:clients",
        "google:4444dddd:personal",
        "google:4444dddd:family",
    ] {
        ctrl.prefs.selected_calendar_ids.insert(id.into());
    }
    ctrl.accounts = vec![
        make_acc(
            lightcal::secure_store::RefreshProvider::Microsoft,
            "1111aaaa",
            "alex@company.com",
            Ms::Connected {
                label: Some("alex@company.com".into()),
            },
            "",
        ),
        make_acc(
            lightcal::secure_store::RefreshProvider::Microsoft,
            "2222bbbb",
            "alex@consulting.eu",
            Ms::Connected {
                label: Some("alex@consulting.eu".into()),
            },
            "",
        ),
        make_acc(
            lightcal::secure_store::RefreshProvider::Google,
            "3333cccc",
            "alex@studio.io",
            Ms::Connected {
                label: Some("alex@studio.io".into()),
            },
            "",
        ),
        make_acc(
            lightcal::secure_store::RefreshProvider::Google,
            "4444dddd",
            "alex@gmail.com",
            Ms::Connected {
                label: Some("alex@gmail.com".into()),
            },
            "",
        ),
    ];
    ctrl.card_expanded
        .insert("account:google:3333cccc".into(), true);
    shot(ctrl, "accounts-multi")?;

    // Long locale verification for multi-account layout.
    ctrl.prefs.set_locale(LocaleCode::Ru);
    ctrl.prefs.theme = ThemePreference::Light;
    ctrl.sync_to_ui(ui);
    helper.render_to_png(
        &out_dir.join("settings-accounts-multi-light-ru.png"),
        476,
        456,
    )?;
    ctrl.prefs.set_locale(LocaleCode::De);
    ctrl.sync_to_ui(ui);
    helper.render_to_png(
        &out_dir.join("settings-accounts-multi-light-de.png"),
        476,
        456,
    )?;
    ctrl.prefs.set_locale(LocaleCode::En);

    // One expired account among working ones (strip visible even while collapsed).
    ctrl.accounts[0].state = Ms::NeedsSignIn;
    ctrl.accounts[2].state = Ms::Unavailable {
        saved_credentials: true,
    };
    ctrl.card_expanded.clear();
    shot(ctrl, "accounts-multi-expired")?;

    // Add an account view at 5/5 Outlook limit and 2/5 Google.
    reset(ctrl);
    ctrl.settings_tab = 1;
    ctrl.add_account_open = true;
    for i in 0..5 {
        ctrl.accounts.push(make_acc(
            lightcal::secure_store::RefreshProvider::Microsoft,
            &format!("0000000{i}"),
            &format!("user{i}@org.com"),
            Ms::Connected {
                label: Some(format!("user{i}@org.com")),
            },
            "",
        ));
    }
    for i in 0..2 {
        ctrl.accounts.push(make_acc(
            lightcal::secure_store::RefreshProvider::Google,
            &format!("aaaa000{i}"),
            &format!("alex{i}@gmail.com"),
            Ms::Connected {
                label: Some(format!("alex{i}@gmail.com")),
            },
            "",
        ));
    }
    shot(ctrl, "accounts-add-limit")?;

    // Storage recovery card (2nd decrypt failure / Start over).
    reset(ctrl);
    ctrl.settings_tab = 1;
    ctrl.provider.sources.clear();
    ctrl.storage_issue = Some(lightcal::calendars::StorageIssue::DecryptFailed {
        legacy: false,
        message: "simulated".into(),
    });
    ctrl.decrypt_failures_in_process = 2;
    shot(ctrl, "accounts-storage-error")?;

    // No selection, no calendars, add account over existing accounts.
    reset(ctrl);
    connect(ctrl);
    ctrl.settings_tab = 1;
    ctrl.prefs.selected_calendar_ids.clear();
    shot(ctrl, "accounts-no-selection")?;
    ctrl.add_account_open = true;
    shot(ctrl, "accounts-add")?;
    ctrl.add_account_open = false;
    ctrl.provider.sources.clear();
    ctrl.accounts = vec![make_acc(
        lightcal::secure_store::RefreshProvider::Microsoft,
        "legacy",
        "alex@work.example",
        Ms::Connected {
            label: Some("alex@work.example".into()),
        },
        "",
    )];
    shot(ctrl, "accounts-no-calendars")?;

    // Windows calendars: access denied, plus an ICS feed.
    reset(ctrl);
    ctrl.settings_tab = 1;
    ctrl.prefs.windows_calendars_enabled = true;
    ctrl.calendars_access_denied = true;
    ctrl.provider.status = ProviderStatus::AccessDenied;
    ctrl.provider.sources = vec![source("ics:fixture", "Team rota", "#10B981")];
    ctrl.prefs
        .selected_calendar_ids
        .insert("ics:fixture".into());
    shot(ctrl, "accounts-windows-denied")?;

    // About states.
    reset(ctrl);
    ctrl.settings_tab = 3;
    shot(ctrl, "about")?;
    ctrl.update_state = UpdateCheckState::Checking;
    shot(ctrl, "about-checking")?;
    ctrl.update_state = UpdateCheckState::UpToDate {
        current_version: lightcal::version::VERSION.into(),
    };
    shot(ctrl, "about-up-to-date")?;
    ctrl.settings_tab = 2;
    shot(ctrl, "app-up-to-date")?;
    ctrl.settings_tab = 3;
    ctrl.update_state = UpdateCheckState::UpdateAvailable {
        current_version: lightcal::version::VERSION.into(),
        latest_version: "9.9.9".into(),
        release_url: "https://github.com/andmetoo/lightcal/releases/tag/v9.9.9".into(),
    };
    shot(ctrl, "about-update-available")?;
    ctrl.settings_tab = 2;
    shot(ctrl, "app-update-available")?;
    ctrl.settings_tab = 3;
    ctrl.install_status = "Update verification failed: the signer does not match the configured certificate. The existing installation was not replaced.".into();
    shot(ctrl, "about-install-error")?;
    ctrl.install_status.clear();
    ctrl.update_state = UpdateCheckState::Offline;
    shot(ctrl, "about-offline")?;
    ctrl.update_state = UpdateCheckState::RateLimited;
    shot(ctrl, "about-error")?;

    // Time format on the 12-hour clock.
    reset(ctrl);
    ctrl.settings_tab = 0;
    ctrl.prefs.time_format = TimeFormat::H12;
    shot(ctrl, "calendar-12h")?;
    ctrl.prefs.time_format = TimeFormat::H24;

    // The end of the Calendar tab, below the fold, with Koi selected: its label in every
    // language next to the decoration track.
    for locale in LocaleCode::ALL {
        let path = out_dir.join(format!(
            "settings-calendar-end-light-{}.png",
            locale.as_str()
        ));
        if !snapshot_matches_filter(&path) {
            continue;
        }
        reset(ctrl);
        ctrl.prefs.set_locale(locale);
        ctrl.prefs
            .set_decoration(lightcal::preferences::CalendarDecoration::Koi);
        ctrl.settings_tab = 0;
        ctrl.prefs.theme = ThemePreference::Light;
        ctrl.sync_to_ui(ui);
        // Lay the tab out at settings size before scrolling it.
        helper.prepare_layout(476, 456);
        let scroll = |delta_y| {
            ui.window()
                .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                    position: slint::LogicalPosition::new(220.0, 220.0),
                    delta_x: 0.0,
                    delta_y,
                });
        };
        scroll(-1000.0);
        helper.render_to_png(&path, 476, 456)?;
        scroll(1000.0);
    }

    // Winter settings Calendar tab (Dec 1 – Mar 1): three-segment Decoration track with Snow.
    let saved_today = ctrl.cal_state.today;
    ctrl.cal_state
        .update_today(LocalDate::new(2026, 12, 9).unwrap());
    for (name, locale, theme) in [
        (
            "settings-calendar-winter-light",
            LocaleCode::En,
            ThemePreference::Light,
        ),
        (
            "settings-calendar-winter-dark",
            LocaleCode::En,
            ThemePreference::Dark,
        ),
        (
            "settings-calendar-winter-de-light",
            LocaleCode::De,
            ThemePreference::Light,
        ),
        (
            "settings-calendar-winter-ru-light",
            LocaleCode::Ru,
            ThemePreference::Light,
        ),
        (
            "settings-calendar-winter-pt-br-light",
            LocaleCode::PtBr,
            ThemePreference::Light,
        ),
        (
            "settings-calendar-winter-ja-dark",
            LocaleCode::Ja,
            ThemePreference::Dark,
        ),
    ] {
        let path = out_dir.join(format!("{name}.png"));
        if !snapshot_matches_filter(&path) {
            continue;
        }
        reset(ctrl);
        ctrl.prefs.set_locale(locale);
        ctrl.prefs
            .set_decoration(lightcal::preferences::CalendarDecoration::Garland);
        ctrl.settings_tab = 0;
        ctrl.prefs.theme = theme;
        ctrl.sync_to_ui(ui);
        helper.prepare_layout(476, 456);
        let scroll = |delta_y| {
            ui.window()
                .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                    position: slint::LogicalPosition::new(220.0, 220.0),
                    delta_x: 0.0,
                    delta_y,
                });
        };
        scroll(-1000.0);
        helper.render_to_png(&path, 476, 456)?;
        scroll(1000.0);
    }
    ctrl.cal_state.update_today(saved_today);
    ctrl.prefs
        .set_decoration(lightcal::preferences::CalendarDecoration::None);

    // Languages (Languages.dc.html): every tab and About in each non-English language.
    for locale in LocaleCode::ALL.into_iter().filter(|&l| l != LocaleCode::En) {
        reset(ctrl);
        connect(ctrl);
        ctrl.prefs.set_locale(locale);
        ctrl.update_state = UpdateCheckState::UpToDate {
            current_version: lightcal::version::VERSION.into(),
        };
        for (tab, name) in [(0, "calendar"), (1, "accounts"), (2, "app"), (3, "about")] {
            ctrl.settings_tab = tab;
            for theme in themes {
                ctrl.prefs.theme = theme;
                ctrl.sync_to_ui(ui);
                helper.render_to_png(
                    &out_dir.join(format!(
                        "settings-{name}-{}-{}.png",
                        theme.as_str(),
                        locale.as_str()
                    )),
                    476,
                    456,
                )?;
            }
        }
        ctrl.settings_tab = 1;
        ctrl.provider.sources.clear();
        ctrl.accounts.clear();
        ctrl.prefs.theme = ThemePreference::Light;
        ctrl.sync_to_ui(ui);
        helper.render_to_png(
            &out_dir.join(format!(
                "settings-accounts-first-run-light-{}.png",
                locale.as_str()
            )),
            476,
            456,
        )?;
        ctrl.settings_tab = 2;
        ctrl.provider.sources = base_provider.sources.clone();
        ctrl.shortcut_error = "Shortcut 'Ctrl + Alt + K' is in use by another application.".into();
        ctrl.conflicting_shortcut = Some("Ctrl + Alt + K".into());
        ctrl.sync_to_ui(ui);
        helper.render_to_png(
            &out_dir.join(format!(
                "settings-app-shortcut-conflict-light-{}.png",
                locale.as_str()
            )),
            476,
            456,
        )?;
    }

    // The open language menu in the Chinese UI, where the UI font is Microsoft YaHei UI
    // and the other scripts come from fallback.
    reset(ctrl);
    ctrl.settings_tab = 2;
    ctrl.prefs.set_locale(LocaleCode::ZhHans);
    ctrl.prefs.theme = ThemePreference::Light;
    ui.set_snapshot_open_menu(2);
    ctrl.sync_to_ui(ui);
    helper.render_to_png(
        &out_dir.join("settings-app-language-menu-light-zh-Hans.png"),
        476,
        456,
    )?;
    ui.set_snapshot_open_menu(0);

    reset(ctrl);
    ctrl.provider = base_provider;
    ctrl.prefs.selected_calendar_ids = base_selection;
    ctrl.prefs.global_shortcut = None;
    ctrl.last_refreshed = None;
    Ok(())
}
