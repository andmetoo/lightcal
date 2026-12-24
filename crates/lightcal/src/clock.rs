//! Clock times as text: the 24-hour and 12-hour formats in every interface language, and
//! reading them back from the local event editor. Times are minutes after midnight, with
//! 1440 for the midnight that ends a day.

use crate::preferences::{LocaleCode, TimeFormat};

/// The midnight that ends a day.
const END_OF_DAY: u16 = 24 * 60;
const NOON: u16 = 12 * 60;

/// Day-half markers as each language writes them (CLDR), and whether they come first.
struct Markers {
    am: &'static str,
    pm: &'static str,
    /// Written before the time, followed by this separator; `None` puts them after it.
    prefix: Option<&'static str>,
}

const fn markers(locale: LocaleCode) -> Markers {
    let (am, pm, prefix) = match locale {
        LocaleCode::Es => ("a.\u{a0}m.", "p.\u{a0}m.", None),
        LocaleCode::Uk => ("дп", "пп", None),
        LocaleCode::Ja => ("午前", "午後", Some("")),
        LocaleCode::ZhHans => ("上午", "下午", Some("")),
        LocaleCode::Ko => ("오전", "오후", Some("\u{a0}")),
        LocaleCode::En | LocaleCode::Ru | LocaleCode::De | LocaleCode::Fr | LocaleCode::PtBr => {
            ("AM", "PM", None)
        }
    };
    Markers { am, pm, prefix }
}

const fn is_pm(minutes: u16) -> bool {
    minutes % END_OF_DAY >= NOON
}

/// `H:MM` on the 12-hour clock, without its marker. Noon and midnight are 12, or 0 in
/// Japanese, where 午後0:30 is half past noon.
fn twelve_hour_digits(locale: LocaleCode, minutes: u16) -> String {
    let hour = match minutes / 60 % 12 {
        0 if locale != LocaleCode::Ja => 12,
        hour => hour,
    };
    format!("{hour}:{:02}", minutes % 60)
}

fn with_marker(locale: LocaleCode, pm: bool, digits: &str) -> String {
    let markers = markers(locale);
    let marker = if pm { markers.pm } else { markers.am };
    match markers.prefix {
        Some(separator) => format!("{marker}{separator}{digits}"),
        None => format!("{digits}\u{a0}{marker}"),
    }
}

/// "14:30" or "2:30 PM". Minute 1440 is "24:00" or "12:00 AM".
pub fn format_clock(locale: LocaleCode, format: TimeFormat, minutes: u16) -> String {
    match format {
        TimeFormat::H24 => format!("{:02}:{:02}", minutes / 60, minutes % 60),
        TimeFormat::H12 => {
            with_marker(locale, is_pm(minutes), &twelve_hour_digits(locale, minutes))
        }
    }
}

/// "10:00–11:00", "10:00–11:00 AM" or "11:00 AM–1:00 PM". Both ends share one marker only
/// when `duration` (in minutes) keeps them in the same half of the same day.
pub fn format_clock_range(
    locale: LocaleCode,
    format: TimeFormat,
    start: u16,
    end: u16,
    duration: i64,
) -> String {
    if format == TimeFormat::H12
        && is_pm(start) == is_pm(end)
        && (0..i64::from(NOON)).contains(&duration)
    {
        let digits = format!(
            "{}–{}",
            twelve_hour_digits(locale, start),
            twelve_hour_digits(locale, end)
        );
        return with_marker(locale, is_pm(start), &digits);
    }
    format!(
        "{}–{}",
        format_clock(locale, format, start),
        format_clock(locale, format, end)
    )
}

/// `H:MM` or `HH:MM` on the 24-hour clock, `24:00` included. Accepts full-width digits
/// and colons, which Japanese and Chinese input methods type.
fn parse_24(text: &str) -> Option<u16> {
    let normalized: String = text.trim().chars().map(to_half_width).collect();
    let (hours, minutes) = digits(&normalized)?;
    let total = hours * 60 + minutes;
    (total <= END_OF_DAY).then_some(total)
}

/// The two numbers of `H:MM` or `HH:MM`, with minutes below 60.
fn digits(text: &str) -> Option<(u16, u16)> {
    let (hours, minutes) = text.split_once(':')?;
    if hours.is_empty()
        || hours.len() > 2
        || minutes.len() != 2
        || !hours
            .bytes()
            .chain(minutes.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let (hours, minutes): (u16, u16) = (hours.parse().ok()?, minutes.parse().ok()?);
    (minutes < 60).then_some((hours, minutes))
}

/// Whether a lower-case marker without dots or spaces means PM; `None` when it is not a
/// marker. Every language's marker is read in every language, so a language change never
/// invalidates a typed time.
fn marker_is_pm(marker: &str) -> Option<bool> {
    match marker {
        "am" | "a" | "дп" | "午前" | "上午" | "오전" => Some(false),
        "pm" | "p" | "пп" | "午後" | "下午" | "오후" => Some(true),
        _ => None,
    }
}

/// Full-width forms, which Japanese and Chinese input methods type, as their ASCII ones.
fn to_half_width(c: char) -> char {
    match c {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

/// Unmarked times that could be either AM or PM: 1:00–12:59 in general, plus 0:00–0:59
/// in Japanese, where noon is 午後0:00 and midnight is 午前0:00.
const fn is_ambiguous_unmarked(locale: LocaleCode, total: u16) -> bool {
    let start = if matches!(locale, LocaleCode::Ja) {
        0
    } else {
        60
    };
    total >= start && total < NOON + 60
}

/// A 12-hour input as minutes after midnight, and whether it had a marker: "2:30 PM",
/// "2:30pm", "2 p. m." or "午後2:30". A time without a marker is read only when it cannot be
/// mistaken: "14:30" (and "0:30" outside Japanese), never "2:30".
fn parse_12(locale: LocaleCode, text: &str) -> Option<(u16, bool)> {
    let text: String = text
        .chars()
        .map(to_half_width)
        .flat_map(char::to_lowercase)
        .collect();
    // The time runs from the first digit to the last. Dots and spaces are dropped only
    // within a marker on one side of the time: inside, "1.2 PM" must not turn into 12 PM,
    // and split markers like "a 2:30 m" or stray dots like ".14:30." are rejected.
    let first = text.find(|c: char| c.is_ascii_digit())?;
    let last = text.rfind(|c: char| c.is_ascii_digit())?;
    let time = &text[first..=last];
    let prefix = text[..first].trim();
    let suffix = text[last + 1..].trim();
    if !prefix.is_empty() && !suffix.is_empty() {
        return None;
    }
    let raw_marker = if prefix.is_empty() { suffix } else { prefix };
    if raw_marker.is_empty() {
        return parse_24(time)
            .filter(|&total| !is_ambiguous_unmarked(locale, total))
            .map(|total| (total, false));
    }
    let marker: String = raw_marker
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '.')
        .collect();
    let pm = marker_is_pm(&marker)?;
    let (hours, minutes) = if time.contains(':') {
        digits(time)?
    } else {
        digits(&format!("{time}:00"))?
    };
    (hours <= 12).then_some((hours % 12 * 60 + minutes + if pm { NOON } else { 0 }, true))
}

/// A typed start time as minutes after midnight.
pub fn parse_start(locale: LocaleCode, format: TimeFormat, text: &str) -> Option<u16> {
    match format {
        TimeFormat::H24 => parse_24(text),
        TimeFormat::H12 => parse_12(locale, text).map(|(minutes, _)| minutes),
    }
}

/// A typed end time as minutes after midnight. The 12-hour clock has no `24:00`, so
/// 12:00 AM is the midnight that ends the day; an unmarked `0:00` stays the one that
/// starts it, as on the 24-hour clock.
pub fn parse_end(locale: LocaleCode, format: TimeFormat, text: &str) -> Option<u16> {
    match format {
        TimeFormat::H24 => parse_24(text),
        TimeFormat::H12 => parse_12(locale, text).map(|parsed| match parsed {
            (0, true) => END_OF_DAY,
            (minutes, _) => minutes,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TimeFormat::{H12, H24};

    /// Non-breaking spaces as plain ones, for readable expectations.
    fn plain(text: String) -> String {
        text.replace('\u{a0}', " ")
    }

    #[test]
    fn twelve_hour_times_handle_noon_and_midnight() {
        let en = |minutes| plain(format_clock(LocaleCode::En, H12, minutes));
        assert_eq!(en(0), "12:00 AM");
        assert_eq!(en(59), "12:59 AM");
        assert_eq!(en(60), "1:00 AM");
        assert_eq!(en(719), "11:59 AM");
        assert_eq!(en(720), "12:00 PM");
        assert_eq!(en(870), "2:30 PM");
        assert_eq!(en(1439), "11:59 PM");
        assert_eq!(en(1440), "12:00 AM");
        assert_eq!(format_clock(LocaleCode::En, H24, 545), "09:05");
        assert_eq!(format_clock(LocaleCode::En, H24, 1440), "24:00");
    }

    #[test]
    fn each_language_writes_its_own_markers() {
        for (locale, expected) in [
            (LocaleCode::En, "2:30 PM"),
            (LocaleCode::Es, "2:30 p. m."),
            (LocaleCode::Uk, "2:30 пп"),
            (LocaleCode::Ja, "午後2:30"),
            (LocaleCode::ZhHans, "下午2:30"),
            (LocaleCode::Ko, "오후 2:30"),
        ] {
            assert_eq!(plain(format_clock(locale, H12, 870)), expected);
        }
        assert_eq!(format_clock(LocaleCode::Ja, H12, 750), "午後0:30");
        assert_eq!(format_clock(LocaleCode::ZhHans, H12, 750), "下午12:30");
    }

    #[test]
    fn ranges_share_a_marker_only_within_one_half_of_a_day() {
        let en = |start, end, duration| {
            plain(format_clock_range(
                LocaleCode::En,
                H12,
                start,
                end,
                duration,
            ))
        };
        assert_eq!(en(600, 660, 60), "10:00–11:00 AM");
        assert_eq!(en(660, 780, 120), "11:00 AM–1:00 PM");
        assert_eq!(en(1380, 1440, 60), "11:00 PM–12:00 AM");
        assert_eq!(en(0, 1440, 1440), "12:00 AM–12:00 AM");
        // The next morning is another day's AM.
        assert_eq!(en(600, 660, 1500), "10:00 AM–11:00 AM");
        assert_eq!(
            format_clock_range(LocaleCode::Ja, H12, 600, 660, 60),
            "午前10:00–11:00"
        );
        assert_eq!(
            format_clock_range(LocaleCode::En, H24, 600, 660, 60),
            "10:00–11:00"
        );
    }

    #[test]
    fn twenty_four_hour_input_allows_24_00() {
        assert_eq!(parse_start(LocaleCode::En, H24, "09:30"), Some(570));
        assert_eq!(parse_start(LocaleCode::En, H24, " 9:05 "), Some(545));
        assert_eq!(parse_start(LocaleCode::Ja, H24, "１４：３０"), Some(870));
        assert_eq!(parse_end(LocaleCode::En, H24, "24:00"), Some(1440));
        assert_eq!(parse_end(LocaleCode::En, H24, "00:00"), Some(0));
        for bad in [
            "24:01", "9", "9:5", "12:60", "ab:cd", "", "-1:00", "123:00", "9:30 PM",
        ] {
            assert_eq!(parse_start(LocaleCode::En, H24, bad), None, "{bad}");
        }
    }

    #[test]
    fn twelve_hour_input_is_forgiving_but_never_guesses() {
        for (text, expected) in [
            ("2:30 PM", 870),
            ("2:30pm", 870),
            ("02:30 p.m.", 870),
            ("2 p", 840),
            ("12 AM", 0),
            ("12:30 PM", 750),
            ("午後0:30", 750),
            ("下午2：30", 870),
            ("午後２：３０", 870),
            ("午前　９：０５", 545),
            ("２：３０ＰＭ", 870),
            ("14:30", 870),
            ("0:30", 30),
        ] {
            assert_eq!(
                parse_start(LocaleCode::En, H12, text),
                Some(expected),
                "{text}"
            );
        }
        for bad in [
            "2:30",
            "12:30",
            "9",
            "13:00 PM",
            "2:60 PM",
            "PM",
            "",
            "AM 2 PM",
            "a 2:30 m",
            "午 2:30 後",
            "14:30.",
            ".14:30.",
            "24:01",
            "1.2 PM",
            "1 2 PM",
            "1.0 pm",
            "9.30 PM",
            "noon",
        ] {
            assert_eq!(parse_start(LocaleCode::En, H12, bad), None, "{bad}");
        }
        // In Japanese, 0:30 without 午前/午後 is ambiguous (午前0:30 vs 午後0:30).
        assert_eq!(parse_start(LocaleCode::Ja, H12, "0:30"), None);
        assert_eq!(parse_start(LocaleCode::Ja, H12, "午前0:30"), Some(30));
        assert_eq!(parse_start(LocaleCode::Ja, H12, "午後0:30"), Some(750));
        assert_eq!(parse_start(LocaleCode::Ja, H12, "14:30"), Some(870));
        assert_eq!(parse_end(LocaleCode::En, H12, "12:00 AM"), Some(1440));
        assert_eq!(parse_end(LocaleCode::En, H12, "24:00"), Some(1440));
        assert_eq!(parse_end(LocaleCode::En, H12, "00:00"), Some(0));
    }

    #[test]
    fn every_minute_reads_back_in_every_language() {
        for locale in LocaleCode::ALL {
            for format in [H24, H12] {
                for minutes in 0..1440 {
                    let text = format_clock(locale, format, minutes);
                    assert_eq!(parse_start(locale, format, &text), Some(minutes), "{text}");
                }
                let end = format_clock(locale, format, 1440);
                assert_eq!(parse_end(locale, format, &end), Some(1440), "{end}");
            }
        }
    }
}
