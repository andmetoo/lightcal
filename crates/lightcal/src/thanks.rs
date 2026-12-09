//! Persistent one-time state for the Thank-You & Quick-Share dialog.
//!
//! Stored separately from `preferences.json` inside the Lightcal data directory so
//! upgrades, reinstalls (which preserve user data), and corrupt preferences never
//! reset the prompt and nag the user again.

use calendar_core::LocalDate;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Minimum number of calendar opens before showing the one-time thank-you dialog.
pub const MIN_OPENS: u32 = 5;
/// Minimum number of distinct calendar days of use before showing the dialog.
pub const MIN_DAYS: usize = 3;

const STATE_FILE: &str = "thanks-prompt.json";
const MAX_STATE_BYTES: u64 = 64 * 1024;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThanksState {
    pub shown: bool,
    pub opens: u32,
    pub days: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ThanksStore {
    path: PathBuf,
}

impl ThanksStore {
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self {
            path: data_dir.as_ref().join(STATE_FILE),
        }
    }

    pub fn file_path(&self) -> &Path {
        &self.path
    }

    /// Reads the persisted state. Any existing unreadable, oversized, or corrupted file fails
    /// closed (`shown: true`) so broken disk state never causes repeated prompts.
    pub fn load(&self) -> ThanksState {
        let fail_closed = ThanksState {
            shown: true,
            ..ThanksState::default()
        };
        let file = match fs::File::open(&self.path) {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::NotFound => return ThanksState::default(),
            Err(_) => return fail_closed,
        };
        let mut bytes = Vec::new();
        if file
            .take(MAX_STATE_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() as u64 > MAX_STATE_BYTES
        {
            return fail_closed;
        }
        serde_json::from_slice(&bytes).unwrap_or(fail_closed)
    }

    pub fn save(&self, state: &ThanksState) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let payload = serde_json::to_vec_pretty(state)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        let nonce = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp = self.path.with_extension(format!("json.tmp.{nonce}"));
        {
            let mut file = fs::File::create(&temp)?;
            file.write_all(&payload)?;
            file.sync_all()?;
        }
        fs::rename(&temp, &self.path).inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })
    }

    /// Records a calendar open on `today`. Returns `true` at most once ever when the user
    /// reaches both `MIN_OPENS` opens and `MIN_DAYS` distinct days and the `shown: true`
    /// marker is safely persisted.
    pub fn record_open_and_should_show(&self, today: LocalDate) -> bool {
        let mut state = self.load();
        if state.shown {
            return false;
        }
        state.opens = state.opens.saturating_add(1);
        let day_key = format!("{:04}-{:02}-{:02}", today.year, today.month, today.day);
        if !state.days.contains(&day_key) && state.days.len() < MIN_DAYS {
            state.days.push(day_key);
        }
        if state.opens >= MIN_OPENS && state.days.len() >= MIN_DAYS {
            state.shown = true;
            // Fail closed if persistence fails (e.g., read-only directory) so it never nags.
            return self.save(&state).is_ok();
        }
        let _ = self.save(&state);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "lightcal-thanks-{label}-{}-{id}",
            std::process::id()
        ))
    }

    #[test]
    fn triggers_strictly_once_after_threshold_across_reopens_and_store_recreation() {
        let dir = temp_dir("once");
        let _ = fs::remove_dir_all(&dir);
        let d1 = LocalDate::new(2026, 12, 1).unwrap();
        let d2 = LocalDate::new(2026, 12, 2).unwrap();
        let d3 = LocalDate::new(2026, 12, 3).unwrap();

        let store = ThanksStore::new(&dir);
        // 5 opens on only 2 distinct days must not trigger yet.
        assert!(!store.record_open_and_should_show(d1));
        assert!(!store.record_open_and_should_show(d1));
        assert!(!store.record_open_and_should_show(d2));
        assert!(!store.record_open_and_should_show(d2));
        assert!(!store.record_open_and_should_show(d2));

        // First open on day 3 satisfies both >= 5 opens and >= 3 distinct days.
        assert!(store.record_open_and_should_show(d3));

        // Subsequent opens never trigger again, even across fresh store instances (update/reinstall).
        assert!(!store.record_open_and_should_show(d3));
        let reinstalled = ThanksStore::new(&dir);
        assert!(!reinstalled.record_open_and_should_show(d3.add_days(30)));
        assert!(reinstalled.load().shown);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn requires_minimum_opens_even_across_many_days() {
        let dir = temp_dir("min_opens");
        let _ = fs::remove_dir_all(&dir);
        let base = LocalDate::new(2026, 12, 1).unwrap();
        let store = ThanksStore::new(&dir);

        for offset in 0..4 {
            assert!(!store.record_open_and_should_show(base.add_days(offset)));
        }
        assert!(store.record_open_and_should_show(base.add_days(4)));
        assert!(!store.record_open_and_should_show(base.add_days(5)));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_existing_state_fails_closed() {
        let dir = temp_dir("corrupt");
        fs::create_dir_all(&dir).unwrap();
        let store = ThanksStore::new(&dir);
        fs::write(store.file_path(), b"{not valid json").unwrap();

        let base = LocalDate::new(2026, 12, 1).unwrap();
        for offset in 0..10 {
            assert!(!store.record_open_and_should_show(base.add_days(offset)));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_or_directory_state_fails_closed() {
        let dir = temp_dir("unreadable");
        let store = ThanksStore::new(&dir);
        fs::create_dir_all(store.file_path()).unwrap();

        let today = LocalDate::new(2026, 12, 1).unwrap();
        assert!(store.load().shown);
        assert!(!store.record_open_and_should_show(today));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_state_file_fails_closed() {
        let dir = temp_dir("oversized");
        fs::create_dir_all(&dir).unwrap();
        let store = ThanksStore::new(&dir);
        let oversized = vec![b' '; (MAX_STATE_BYTES as usize) + 16];
        fs::write(store.file_path(), oversized).unwrap();

        let today = LocalDate::new(2026, 12, 1).unwrap();
        assert!(store.load().shown);
        assert!(!store.record_open_and_should_show(today));

        let _ = fs::remove_dir_all(&dir);
    }
}
