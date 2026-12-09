//! Cheerful chasing Morse-code envelope for Lightcal's seasonal winter garland.
//!
//! Encodes `WINTER_MORSE_MESSAGE` using International Morse timing (`dot = 1`, `dash = 3`,
//! intra-character gap = `1`, inter-character gap = `3`, word gap = `7`) padded with a short
//! trailing pause so the total sequence length fits seamlessly into [`WINTER_MORSE_LOOP_SECS`],
//! an exact divisor of `KOI_CLOCK_WRAP_SECS` (`960 s`).

use std::sync::OnceLock;

/// Message encoded across the winter garland's blinking channels.
pub const WINTER_MORSE_MESSAGE: &str = "koona app merry christmas support me";

/// Loop period in seconds; divides `KOI_CLOCK_WRAP_SECS` (`960.0`) evenly (`16` times).
pub const WINTER_MORSE_LOOP_SECS: f64 = 60.0;

/// Minimum resting filament glow when an incandescent bulb is off between blinks.
const MIN_BRIGHTNESS: f64 = 0.20;

/// Fraction of one dot unit spent rising/falling so transitions span ~2-3 frames at 32 FPS.
const FILAMENT_RAMP_FRAC: f64 = 0.40;

/// Trailing off-units appended after the final letter before the loop repeats.
const TRAILING_PAUSE_UNITS: usize = 11;

fn morse_code(ch: char) -> Option<&'static str> {
    match ch.to_ascii_lowercase() {
        'a' => Some(".-"),
        'b' => Some("-..."),
        'c' => Some("-.-."),
        'd' => Some("-.."),
        'e' => Some("."),
        'f' => Some("..-."),
        'g' => Some("--."),
        'h' => Some("...."),
        'i' => Some(".."),
        'j' => Some(".---"),
        'k' => Some("-.-"),
        'l' => Some(".-.."),
        'm' => Some("--"),
        'n' => Some("-."),
        'o' => Some("---"),
        'p' => Some(".--."),
        'q' => Some("--.-"),
        'r' => Some(".-."),
        's' => Some("..."),
        't' => Some("-"),
        'u' => Some("..-"),
        'v' => Some("...-"),
        'w' => Some(".--"),
        'x' => Some("-..-"),
        'y' => Some("-.--"),
        'z' => Some("--.."),
        _ => None,
    }
}

/// Encodes an ASCII message into fixed-width ITU Morse dot units with trailing off-time.
pub fn encode_morse_units(message: &str, trailing_pause_units: usize) -> Vec<bool> {
    let mut units = Vec::new();
    let mut first_word = true;
    for word in message.split_whitespace() {
        if !word.chars().any(|ch| morse_code(ch).is_some()) {
            continue;
        }
        if !first_word {
            units.extend(std::iter::repeat_n(false, 7));
        }
        first_word = false;

        let mut first_char = true;
        for ch in word.chars() {
            let Some(code) = morse_code(ch) else {
                continue;
            };
            if !first_char {
                units.extend(std::iter::repeat_n(false, 3));
            }
            first_char = false;

            let mut first_sym = true;
            for sym in code.bytes() {
                if !first_sym {
                    units.push(false);
                }
                first_sym = false;
                let len = if sym == b'-' { 3 } else { 1 };
                units.extend(std::iter::repeat_n(true, len));
            }
        }
    }
    units.extend(std::iter::repeat_n(false, trailing_pause_units));
    units
}

fn cached_winter_units() -> &'static [bool] {
    static UNITS: OnceLock<Vec<bool>> = OnceLock::new();
    UNITS
        .get_or_init(|| encode_morse_units(WINTER_MORSE_MESSAGE, TRAILING_PAUSE_UNITS))
        .as_slice()
}

fn sample_unit_smooth(units: &[bool], unit_pos: f64) -> f32 {
    let n = units.len();
    let wrapped = unit_pos.rem_euclid(n as f64);
    let idx = (wrapped.floor() as usize) % n;
    let frac = wrapped - (idx as f64);
    let cur = if units[idx] { 1.0 } else { 0.0 };
    let prev = if units[(idx + n - 1) % n] { 1.0 } else { 0.0 };
    let ramp = (frac / FILAMENT_RAMP_FRAC).min(1.0);
    let level = prev + (cur - prev) * ramp;
    (MIN_BRIGHTNESS + (1.0 - MIN_BRIGHTNESS) * level) as f32
}

/// Returns three staggered Coca-Cola style chasing brightness channels `[a, b, c]` in `[0.20, 1.0]`
/// for the given clock position `secs`.
pub fn winter_morse_channels(secs: f64) -> [f32; 3] {
    if !secs.is_finite() {
        return [1.0; 3];
    }
    let units = cached_winter_units();
    let phase = secs.rem_euclid(WINTER_MORSE_LOOP_SECS) / WINTER_MORSE_LOOP_SECS;
    let u = phase * (units.len() as f64);
    [
        sample_unit_smooth(units, u),
        sample_unit_smooth(units, u - 1.0),
        sample_unit_smooth(units, u - 2.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_morse_units(units: &[bool]) -> String {
        let lookup = |pattern: &str| -> char {
            ('a'..='z')
                .find(|&c| morse_code(c) == Some(pattern))
                .unwrap_or_else(|| panic!("unknown morse pattern {pattern:?}"))
        };

        let mut out = String::new();
        let mut cur_letter = String::new();
        let mut i = 0;
        // Strip trailing pause
        let end = units.iter().rposition(|&b| b).map_or(0, |p| p + 1);
        while i < end {
            if units[i] {
                let start = i;
                while i < end && units[i] {
                    i += 1;
                }
                match i - start {
                    1 => cur_letter.push('.'),
                    3 => cur_letter.push('-'),
                    other => panic!("unexpected ON run length {other}"),
                }
            } else {
                let start = i;
                while i < end && !units[i] {
                    i += 1;
                }
                match i - start {
                    1 => {}
                    3 => {
                        out.push(lookup(&cur_letter));
                        cur_letter.clear();
                    }
                    7 => {
                        out.push(lookup(&cur_letter));
                        cur_letter.clear();
                        out.push(' ');
                    }
                    other => panic!("unexpected OFF run length {other}"),
                }
            }
        }
        if !cur_letter.is_empty() {
            out.push(lookup(&cur_letter));
        }
        out
    }

    #[test]
    fn morse_roundtrips_koona_christmas_message_and_totals_340_units() {
        let units = encode_morse_units(WINTER_MORSE_MESSAGE, TRAILING_PAUSE_UNITS);
        assert_eq!(units.len(), 340);
        let decoded = decode_morse_units(&units);
        assert_eq!(decoded, WINTER_MORSE_MESSAGE);
    }

    #[test]
    fn morse_channels_stay_in_bounds_and_wrap_cleanly_at_loop_period() {
        for step in 0..=240 {
            let secs = f64::from(step) * 0.25;
            let [a, b, c] = winter_morse_channels(secs);
            for v in [a, b, c] {
                assert!(
                    (0.20..=1.0).contains(&v),
                    "channel value {v} out of [0.20, 1.0] at {secs}s"
                );
            }
        }
        assert_eq!(
            winter_morse_channels(12.345),
            winter_morse_channels(12.345 + WINTER_MORSE_LOOP_SECS)
        );
    }

    #[test]
    fn morse_encoder_skips_unsupported_only_tokens_without_double_word_gaps() {
        assert_eq!(
            encode_morse_units("hi --- ok", 0),
            encode_morse_units("hi ok", 0)
        );
        assert_eq!(
            encode_morse_units("--- hi ---", 0),
            encode_morse_units("hi", 0)
        );
    }

    #[test]
    fn morse_channels_guard_against_non_finite_clock() {
        assert_eq!(winter_morse_channels(f64::NAN), [1.0, 1.0, 1.0]);
        assert_eq!(winter_morse_channels(f64::INFINITY), [1.0, 1.0, 1.0]);
        assert_eq!(winter_morse_channels(f64::NEG_INFINITY), [1.0, 1.0, 1.0]);
    }
}
