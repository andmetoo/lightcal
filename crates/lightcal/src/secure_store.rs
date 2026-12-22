//! Protected account credentials: Windows DPAPI or macOS Keychain.
//!
//! Multi-account storage (ADR 0018) moves accounts and ICS subscriptions to
//! `accounts.dpapi` on Windows and the `"accounts-v2"` Keychain slot on macOS.
//! The legacy single-account store (`credentials.dpapi` / `"default"`) is left
//! byte-for-byte intact during migration so downgrades remain safe, and is only
//! updated when a migrated item is removed (guarded by SHA-256) or during an
//! explicit `start_over`.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "macos"))]
use std::sync::atomic::{AtomicU64, Ordering};

/// Fixed key assigned to accounts migrated from the legacy single-account store.
pub const LEGACY_ACCOUNT_KEY: &str = "legacy";

static CREDENTIAL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[cfg(not(target_os = "macos"))]
static SET_ASIDE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Serializes credential file I/O. The mutex protects ordering only, never in-memory state, so a
/// panic in another holder (now caught instead of aborting) must not disable it for good.
pub fn credential_lock() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    Ok(CREDENTIAL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RefreshProvider {
    Microsoft,
    Google,
}

impl RefreshProvider {
    pub const fn calendar_prefix(self) -> &'static str {
        match self {
            Self::Microsoft => "graph:",
            Self::Google => "google:",
        }
    }

    pub const fn card_prefix(self) -> &'static str {
        match self {
            Self::Microsoft => "account:outlook:",
            Self::Google => "account:google:",
        }
    }

    pub fn card_id(self, key: &str) -> String {
        format!("{}{key}", self.card_prefix())
    }

    pub fn calendar_key_prefix(self, key: &str) -> String {
        format!("{}{key}:", self.calendar_prefix())
    }
}

/// Lowercase hexadecimal SHA-256 digest used to match migrated legacy entries
/// without storing a second copy of any secret token or private feed URL.
pub fn sha256_hex(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Compares two provider account IDs according to ADR 0018:
/// exact for Microsoft (Graph calendar IDs), ASCII case-insensitive for Google (email/calendar ID).
pub fn account_ids_match(provider: RefreshProvider, a: &str, b: &str) -> bool {
    match provider {
        RefreshProvider::Microsoft => a == b,
        RefreshProvider::Google => a.eq_ignore_ascii_case(b),
    }
}

/// Typed storage failure so callers distinguish transient read/decrypt errors
/// from permanently corrupted JSON and pending migration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    ReadFailed { legacy: bool, message: String },
    DecryptFailed { legacy: bool, message: String },
    Corrupted { legacy: bool, message: String },
    WriteFailed(String),
}

impl StoreError {
    pub fn is_legacy(&self) -> bool {
        match self {
            Self::ReadFailed { legacy, .. }
            | Self::DecryptFailed { legacy, .. }
            | Self::Corrupted { legacy, .. } => *legacy,
            Self::WriteFailed(_) => false,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::ReadFailed { message, .. }
            | Self::DecryptFailed { message, .. }
            | Self::Corrupted { message, .. }
            | Self::WriteFailed(message) => message,
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl From<StoreError> for String {
    fn from(value: StoreError) -> Self {
        value.message().to_string()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IcsSubscription {
    pub id: String,
    pub name: String,
    pub url: String,
    pub color: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Credentials {
    pub microsoft_refresh_token: Option<String>,
    #[serde(default)]
    pub microsoft_client_id: Option<String>,
    #[serde(default)]
    pub google_refresh_token: Option<String>,
    #[serde(default)]
    pub google_client_id: Option<String>,
    #[serde(default)]
    pub google_client_secret: Option<String>,
    #[serde(default)]
    pub ics: Vec<IcsSubscription>,
}

impl Credentials {
    pub fn is_empty(&self) -> bool {
        self.microsoft_refresh_token.is_none()
            && self.microsoft_client_id.is_none()
            && self.google_refresh_token.is_none()
            && self.google_client_id.is_none()
            && self.google_client_secret.is_none()
            && self.ics.is_empty()
    }
}

/// One connected OAuth account in `accounts.dpapi` / Keychain `"accounts-v2"`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredAccount {
    /// `"legacy"` for migrated accounts, or 8 lowercase hex characters.
    pub key: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    pub refresh_token: String,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
    /// SHA-256 of the original refresh token when migrated from the legacy store.
    #[serde(default)]
    pub migrated_from_sha256: Option<String>,
}

/// One private ICS subscription in `accounts.dpapi` / Keychain `"accounts-v2"`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredIcsSubscription {
    pub id: String,
    pub name: String,
    pub url: String,
    pub color: String,
    /// SHA-256 of the original feed URL when migrated from the legacy store.
    #[serde(default)]
    pub migrated_from_sha256: Option<String>,
}

impl StoredIcsSubscription {
    pub fn to_subscription(&self) -> IcsSubscription {
        IcsSubscription {
            id: self.id.clone(),
            name: self.name.clone(),
            url: self.url.clone(),
            color: self.color.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountsStoreData {
    #[serde(default)]
    pub google_accounts: Vec<StoredAccount>,
    #[serde(default)]
    pub microsoft_accounts: Vec<StoredAccount>,
    #[serde(default)]
    pub ics: Vec<StoredIcsSubscription>,
}

impl AccountsStoreData {
    pub fn accounts(&self, provider: RefreshProvider) -> &[StoredAccount] {
        match provider {
            RefreshProvider::Microsoft => &self.microsoft_accounts,
            RefreshProvider::Google => &self.google_accounts,
        }
    }

    pub fn accounts_mut(&mut self, provider: RefreshProvider) -> &mut Vec<StoredAccount> {
        match provider {
            RefreshProvider::Microsoft => &mut self.microsoft_accounts,
            RefreshProvider::Google => &mut self.google_accounts,
        }
    }

    pub fn find_by_key(&self, provider: RefreshProvider, key: &str) -> Option<&StoredAccount> {
        self.accounts(provider).iter().find(|acc| acc.key == key)
    }

    pub fn find_by_key_mut(
        &mut self,
        provider: RefreshProvider,
        key: &str,
    ) -> Option<&mut StoredAccount> {
        self.accounts_mut(provider)
            .iter_mut()
            .find(|acc| acc.key == key)
    }

    pub fn find_by_account_id(
        &self,
        provider: RefreshProvider,
        account_id: &str,
    ) -> Option<&StoredAccount> {
        self.accounts(provider).iter().find(|acc| {
            acc.account_id
                .as_deref()
                .is_some_and(|existing| account_ids_match(provider, existing, account_id))
        })
    }

    pub fn is_empty(&self) -> bool {
        self.google_accounts.is_empty() && self.microsoft_accounts.is_empty() && self.ics.is_empty()
    }

    pub fn has_key(&self, key: &str) -> bool {
        key == LEGACY_ACCOUNT_KEY
            || self.google_accounts.iter().any(|acc| acc.key == key)
            || self.microsoft_accounts.iter().any(|acc| acc.key == key)
    }

    /// Converts legacy single-account credentials into the multi-account layout.
    /// Records SHA-256 digests only, never second copies of tokens or URLs.
    pub fn from_legacy(legacy: &Credentials) -> Self {
        let mut out = Self::default();
        if let Some(token) = legacy
            .microsoft_refresh_token
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            out.microsoft_accounts.push(StoredAccount {
                key: LEGACY_ACCOUNT_KEY.to_string(),
                account_id: None,
                label: None,
                refresh_token: token.to_string(),
                client_id: legacy.microsoft_client_id.clone(),
                client_secret: None,
                migrated_from_sha256: Some(sha256_hex(token)),
            });
        }
        if let Some(token) = legacy
            .google_refresh_token
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            out.google_accounts.push(StoredAccount {
                key: LEGACY_ACCOUNT_KEY.to_string(),
                account_id: None,
                label: None,
                refresh_token: token.to_string(),
                client_id: legacy.google_client_id.clone(),
                client_secret: legacy.google_client_secret.clone(),
                migrated_from_sha256: Some(sha256_hex(token)),
            });
        }
        for feed in &legacy.ics {
            out.ics.push(StoredIcsSubscription {
                id: feed.id.clone(),
                name: feed.name.clone(),
                url: feed.url.clone(),
                color: feed.color.clone(),
                migrated_from_sha256: Some(sha256_hex(&feed.url)),
            });
        }
        out
    }
}

/// Generates a unique 8-character lowercase hexadecimal account key.
pub fn new_account_key(existing: &AccountsStoreData) -> Result<String, String> {
    for _ in 0..64 {
        let mut bytes = [0u8; 4];
        getrandom::fill(&mut bytes)
            .map_err(|_| "Secure random generator is unavailable".to_string())?;
        let candidate = format!(
            "{:02x}{:02x}{:02x}{:02x}",
            bytes[0], bytes[1], bytes[2], bytes[3]
        );
        if !existing.has_key(&candidate) {
            return Ok(candidate);
        }
    }
    Err("Could not allocate a unique account key".into())
}

/// True when `key` is a valid account key (`"legacy"` or 8 lowercase hex digits).
pub fn is_valid_account_key(key: &str) -> bool {
    key == LEGACY_ACCOUNT_KEY
        || (key.len() == 8
            && key
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}

/// Applies a rotated refresh token to freshly loaded multi-account data, changing only the
/// matching `(provider, key)` slot when it still holds `started_with`.
/// Returns false (and changes nothing) when the account was disconnected or reconnected since
/// the refresh started, so a slow refresh can never undo a Disconnect.
pub fn merge_rotated_token(
    stored: &mut AccountsStoreData,
    provider: RefreshProvider,
    key: &str,
    started_with: &str,
    rotated: &str,
) -> bool {
    let Some(account) = stored.find_by_key_mut(provider, key) else {
        return false;
    };
    if account.refresh_token != started_with {
        return false;
    }
    account.refresh_token = rotated.to_string();
    true
}

/// Takes the credential lock only for this local read-merge-write, never across network calls.
/// Returns whether the rotated token was stored.
pub fn save_rotated_token(
    store: &SecureStore,
    provider: RefreshProvider,
    key: &str,
    started_with: &str,
    rotated: &str,
) -> Result<bool, StoreError> {
    let _guard = credential_lock().map_err(StoreError::WriteFailed)?;
    let mut stored = store.load_accounts()?;
    if !merge_rotated_token(&mut stored, provider, key, started_with, rotated) {
        return Ok(false);
    }
    store.save_accounts(&stored)?;
    Ok(true)
}

/// Fills missing `account_id` or updates `label` on a saved account under the credential lock.
/// Returns `true` when the store was updated.
pub fn save_account_identity(
    store: &SecureStore,
    provider: RefreshProvider,
    key: &str,
    account_id: Option<&str>,
    label: Option<&str>,
) -> Result<bool, StoreError> {
    let _guard = credential_lock().map_err(StoreError::WriteFailed)?;
    let mut stored = store.load_accounts()?;
    let Some(account) = stored.find_by_key_mut(provider, key) else {
        return Ok(false);
    };
    let mut changed = false;
    if account.account_id.is_none() {
        if let Some(id) = account_id.filter(|s| !s.is_empty()) {
            account.account_id = Some(id.to_string());
            changed = true;
        }
    }
    let normalized_label = label.filter(|s| !s.is_empty()).map(str::to_string);
    if normalized_label.is_some() && account.label != normalized_label {
        account.label = normalized_label;
        changed = true;
    }
    if changed {
        store.save_accounts(&stored)?;
    }
    Ok(changed)
}

/// Outcome of a two-step `start_over` recovery.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartOverOutcome {
    /// Basenames of files moved aside so the user can inspect or delete them.
    pub set_aside_files: Vec<String>,
}

#[cfg(all(test, not(target_os = "macos")))]
type CodecFn = fn(&[u8]) -> Result<Vec<u8>, String>;

pub struct SecureStore {
    dir: PathBuf,
    legacy_path: PathBuf,
    accounts_path: PathBuf,
    #[cfg(all(test, not(target_os = "macos")))]
    protect_override: Option<CodecFn>,
    #[cfg(all(test, not(target_os = "macos")))]
    unprotect_override: Option<CodecFn>,
}

impl SecureStore {
    pub fn new(dir: &Path) -> Self {
        let (legacy_name, accounts_name) = if cfg!(target_os = "macos") {
            ("credentials.keychain", "accounts-v2.keychain")
        } else {
            ("credentials.dpapi", "accounts.dpapi")
        };
        Self {
            dir: dir.to_path_buf(),
            legacy_path: dir.join(legacy_name),
            accounts_path: dir.join(accounts_name),
            #[cfg(all(test, not(target_os = "macos")))]
            protect_override: None,
            #[cfg(all(test, not(target_os = "macos")))]
            unprotect_override: None,
        }
    }

    #[cfg(all(test, not(target_os = "macos")))]
    pub(crate) fn with_codec(dir: &Path, protect_fn: CodecFn, unprotect_fn: CodecFn) -> Self {
        let mut store = Self::new(dir);
        store.protect_override = Some(protect_fn);
        store.unprotect_override = Some(unprotect_fn);
        store
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn legacy_path(&self) -> &Path {
        &self.legacy_path
    }

    pub fn accounts_path(&self) -> &Path {
        &self.accounts_path
    }

    #[cfg(not(target_os = "macos"))]
    fn protect_bytes(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        #[cfg(test)]
        if let Some(f) = self.protect_override {
            return f(bytes);
        }
        protect(bytes)
    }

    #[cfg(not(target_os = "macos"))]
    fn unprotect_bytes(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        #[cfg(test)]
        if let Some(f) = self.unprotect_override {
            return f(bytes);
        }
        unprotect(bytes)
    }

    pub fn check_write_allowed(&self) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        if cfg!(test)
            || std::env::var_os("LIGHTCAL_DATA_DIR").is_some()
            || self.dir != crate::preferences::resolve_data_dir()
        {
            return Err("Direct account sign-in is disabled with isolated application data. Open the installed Lightcal app normally to connect an account.".into());
        }
        Ok(())
    }

    /// Reads the legacy single-account file (`credentials.dpapi`).
    #[cfg(not(target_os = "macos"))]
    fn read_legacy_file(&self) -> Result<Option<Credentials>, StoreError> {
        let bytes = match std::fs::read(&self.legacy_path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => {
                return Err(StoreError::ReadFailed {
                    legacy: true,
                    message: "Could not read protected credentials".into(),
                });
            }
        };
        let decrypted =
            self.unprotect_bytes(&bytes)
                .map_err(|message| StoreError::DecryptFailed {
                    legacy: true,
                    message,
                })?;
        let parsed = serde_json::from_slice(&decrypted).map_err(|_| StoreError::Corrupted {
            legacy: true,
            message: "Stored credentials are invalid; reconnect the account".into(),
        })?;
        Ok(Some(parsed))
    }

    #[cfg(not(target_os = "macos"))]
    fn write_protected_file(
        &self,
        target: &Path,
        temp_prefix: &str,
        bytes: &[u8],
    ) -> Result<(), StoreError> {
        let protected = self.protect_bytes(bytes).map_err(StoreError::WriteFailed)?;
        std::fs::create_dir_all(&self.dir)
            .map_err(|_| StoreError::WriteFailed("Could not create credential directory".into()))?;
        let temp = self.dir.join(format!(
            "{temp_prefix}-{}.tmp",
            crate::calendars::random_key().map_err(StoreError::WriteFailed)?
        ));
        let written = (|| -> std::io::Result<()> {
            use std::io::Write;
            let mut file = std::fs::File::create(&temp)?;
            file.write_all(&protected)?;
            file.sync_all()
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&temp);
            return Err(StoreError::WriteFailed(
                "Could not save protected credentials".into(),
            ));
        }
        if std::fs::rename(&temp, target).is_err() {
            let _ = std::fs::remove_file(&temp);
            return Err(StoreError::WriteFailed(
                "Could not replace protected credentials".into(),
            ));
        }
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    fn save_legacy_file(&self, credentials: &Credentials) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec(credentials)
            .map_err(|_| StoreError::WriteFailed("Could not encode credentials".into()))?;
        self.write_protected_file(&self.legacy_path, "credentials", &bytes)
    }

    /// Loads `accounts.dpapi` (or migrates once from `credentials.dpapi` when missing).
    /// Never overwrites or deletes `credentials.dpapi`, and never writes an empty
    /// `accounts.dpapi` when `credentials.dpapi` exists but cannot be read.
    pub fn load_accounts(&self) -> Result<AccountsStoreData, StoreError> {
        #[cfg(target_os = "macos")]
        {
            if self.check_write_allowed().is_err() {
                return Ok(AccountsStoreData::default());
            }
            crate::platform::macos::load_accounts_or_migrate()
        }
        #[cfg(not(target_os = "macos"))]
        {
            match std::fs::read(&self.accounts_path) {
                Ok(bytes) => {
                    let decrypted = self.unprotect_bytes(&bytes).map_err(|message| {
                        StoreError::DecryptFailed {
                            legacy: false,
                            message,
                        }
                    })?;
                    serde_json::from_slice(&decrypted).map_err(|_| StoreError::Corrupted {
                        legacy: false,
                        message: "Stored accounts are invalid; start over to reconnect".into(),
                    })
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.migrate_from_legacy(),
                Err(_) => Err(StoreError::ReadFailed {
                    legacy: false,
                    message: "Could not read protected accounts".into(),
                }),
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn migrate_from_legacy(&self) -> Result<AccountsStoreData, StoreError> {
        let migrated = match self.read_legacy_file()? {
            None => AccountsStoreData::default(),
            Some(legacy) => AccountsStoreData::from_legacy(&legacy),
        };
        // Persist accounts.dpapi without touching credentials.dpapi.
        self.save_accounts(&migrated)?;
        Ok(migrated)
    }

    /// Saves `accounts.dpapi` (or macOS `"accounts-v2"` Keychain item) atomically.
    pub fn save_accounts(&self, data: &AccountsStoreData) -> Result<(), StoreError> {
        self.check_write_allowed()
            .map_err(StoreError::WriteFailed)?;
        #[cfg(target_os = "macos")]
        {
            crate::platform::macos::save_accounts(data)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let bytes = serde_json::to_vec(data)
                .map_err(|_| StoreError::WriteFailed("Could not encode accounts".into()))?;
            self.write_protected_file(&self.accounts_path, "accounts", &bytes)
        }
    }

    /// Removes a migrated account copy from `credentials.dpapi` (or Keychain `"default"`)
    /// only while the token stored there still hashes to `migrated_sha256`.
    pub fn clear_migrated_legacy_account(
        &self,
        provider: RefreshProvider,
        migrated_sha256: &str,
    ) -> Result<(), StoreError> {
        #[cfg(target_os = "macos")]
        {
            if self.check_write_allowed().is_err() {
                return Ok(());
            }
            crate::platform::macos::clear_migrated_legacy_account(provider, migrated_sha256)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let Some(mut legacy) = self.read_legacy_file()? else {
                return Ok(());
            };
            let matches = match provider {
                RefreshProvider::Microsoft => legacy
                    .microsoft_refresh_token
                    .as_deref()
                    .is_some_and(|t| sha256_hex(t) == migrated_sha256),
                RefreshProvider::Google => legacy
                    .google_refresh_token
                    .as_deref()
                    .is_some_and(|t| sha256_hex(t) == migrated_sha256),
            };
            if !matches {
                return Ok(());
            }
            match provider {
                RefreshProvider::Microsoft => {
                    legacy.microsoft_refresh_token = None;
                    legacy.microsoft_client_id = None;
                }
                RefreshProvider::Google => {
                    legacy.google_refresh_token = None;
                    legacy.google_client_id = None;
                    legacy.google_client_secret = None;
                }
            }
            self.save_legacy_file(&legacy)
        }
    }

    /// Removes a migrated ICS subscription copy from `credentials.dpapi` (or Keychain `"default"`)
    /// only while the entry with `id` still hashes to `migrated_sha256`.
    pub fn clear_migrated_legacy_ics(
        &self,
        id: &str,
        migrated_sha256: &str,
    ) -> Result<(), StoreError> {
        #[cfg(target_os = "macos")]
        {
            let _ = (id, migrated_sha256);
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let Some(mut legacy) = self.read_legacy_file()? else {
                return Ok(());
            };
            let before = legacy.ics.len();
            legacy
                .ics
                .retain(|feed| !(feed.id == id && sha256_hex(&feed.url) == migrated_sha256));
            if legacy.ics.len() != before {
                self.save_legacy_file(&legacy)?;
            }
            Ok(())
        }
    }

    /// Two-step idempotent `start_over` (ADR 0018):
    /// 1. Clear legacy `credentials.dpapi` fields (or rename if corrupted, or if
    ///    `allow_legacy_decrypt_rename` is true on a repeated decrypt failure).
    /// 2. Rename unreadable `accounts.dpapi` (if present) and write an empty `accounts.dpapi`.
    pub fn start_over(
        &self,
        allow_legacy_decrypt_rename: bool,
    ) -> Result<StartOverOutcome, StoreError> {
        self.check_write_allowed()
            .map_err(StoreError::WriteFailed)?;
        #[cfg(target_os = "macos")]
        {
            crate::platform::macos::start_over_keychain(allow_legacy_decrypt_rename)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let mut outcome = StartOverOutcome::default();
            // Step 1: handle credentials.dpapi
            match self.read_legacy_file() {
                Ok(None) => {}
                Ok(Some(legacy)) if legacy.is_empty() => {}
                Ok(Some(_)) => {
                    self.save_legacy_file(&Credentials::default())?;
                }
                Err(StoreError::ReadFailed { message, .. }) => {
                    return Err(StoreError::ReadFailed {
                        legacy: true,
                        message,
                    });
                }
                Err(StoreError::DecryptFailed { message, .. }) => {
                    if !allow_legacy_decrypt_rename {
                        return Err(StoreError::DecryptFailed {
                            legacy: true,
                            message,
                        });
                    }
                    let name = self.rename_aside(&self.legacy_path, "credentials-unreadable")?;
                    outcome.set_aside_files.push(name);
                }
                Err(StoreError::Corrupted { .. }) => {
                    let name = self.rename_aside(&self.legacy_path, "credentials-unreadable")?;
                    outcome.set_aside_files.push(name);
                }
                Err(other) => return Err(other),
            }

            // Step 2: set aside accounts.dpapi (if present) and write empty lists
            if self.accounts_path.exists() {
                let name = self.rename_aside(&self.accounts_path, "accounts-unreadable")?;
                outcome.set_aside_files.push(name);
            }
            self.save_accounts(&AccountsStoreData::default())?;
            Ok(outcome)
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn rename_aside(&self, path: &Path, stem: &str) -> Result<String, StoreError> {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        for attempt in 0..1000u32 {
            let suffix = if attempt == 0 {
                format!("{stem}-{ts}.dpapi")
            } else {
                let seq = SET_ASIDE_COUNTER.fetch_add(1, Ordering::Relaxed);
                format!("{stem}-{ts}-{attempt}-{seq}.dpapi")
            };
            let dest = self.dir.join(&suffix);
            if dest.exists() {
                continue;
            }
            std::fs::rename(path, &dest).map_err(|_| StoreError::ReadFailed {
                legacy: stem.starts_with("credentials"),
                message: "Could not move unreadable credentials file aside".into(),
            })?;
            return Ok(suffix);
        }
        Err(StoreError::WriteFailed(
            "Could not choose a filename for unreadable credentials".into(),
        ))
    }

    /// Legacy load API kept for tests and macOS helpers.
    pub fn load(&self) -> Result<Credentials, String> {
        #[cfg(target_os = "macos")]
        {
            if self.check_write_allowed().is_err() {
                return Ok(Credentials::default());
            }
            crate::platform::macos::load_credentials()
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.read_legacy_file()
                .map(Option::unwrap_or_default)
                .map_err(String::from)
        }
    }

    /// Legacy save API kept for tests and macOS helpers.
    pub fn save(&self, credentials: &Credentials) -> Result<(), String> {
        self.check_write_allowed()?;
        #[cfg(target_os = "macos")]
        {
            crate::platform::macos::save_credentials(credentials)
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.save_legacy_file(credentials).map_err(String::from)
        }
    }
}

#[cfg(windows)]
fn transform(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).map_err(|_| "Credentials are too large")?,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // DPAPI copies the borrowed input and allocates output with LocalAlloc.
    let ok = unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 {
        return Err("Windows could not protect/unlock credentials for this user".into());
    }
    let result =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe {
        LocalFree(output.pbData as *mut _);
    }
    Ok(result)
}

#[cfg(windows)]
fn protect(bytes: &[u8]) -> Result<Vec<u8>, String> {
    transform(bytes, true)
}

#[cfg(windows)]
fn unprotect(bytes: &[u8]) -> Result<Vec<u8>, String> {
    transform(bytes, false)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn protect(_: &[u8]) -> Result<Vec<u8>, String> {
    Err("Protected credential storage is not implemented on this platform".into())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn unprotect(_: &[u8]) -> Result<Vec<u8>, String> {
    Err("Protected credential storage is not implemented on this platform".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_os = "macos"))]
    fn passthrough(bytes: &[u8]) -> Result<Vec<u8>, String> {
        Ok(bytes.to_vec())
    }

    #[cfg(not(target_os = "macos"))]
    fn always_fail_decrypt(_: &[u8]) -> Result<Vec<u8>, String> {
        Err("simulated decrypt failure".into())
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lightcal-store-{label}-{}",
            crate::calendars::random_key().unwrap()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(not(target_os = "macos"))]
    fn legacy_fixture() -> Credentials {
        Credentials {
            microsoft_refresh_token: Some("ms-old-token".into()),
            microsoft_client_id: Some("00000000-0000-0000-0000-000000000000".into()),
            google_refresh_token: Some("g-old-token".into()),
            google_client_id: Some("1234-abc.apps.googleusercontent.com".into()),
            google_client_secret: Some("GOCSPX-secret-12345".into()),
            ics: vec![IcsSubscription {
                id: "ics:1".into(),
                name: "Feed".into(),
                url: "https://example.com/a.ics".into(),
                color: "#10B981".into(),
            }],
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn isolated_tests_never_read_or_write_the_real_keychain() {
        let dir = temp_dir("keychain-isolated");
        let store = SecureStore::new(&dir);
        assert!(store.load_accounts().unwrap().is_empty());
        assert!(store
            .save_accounts(&AccountsStoreData::default())
            .unwrap_err()
            .message()
            .contains("isolated application data"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn credential_lock_recovers_after_a_holder_panics() {
        let poisoner = std::thread::spawn(|| {
            let _guard = credential_lock().unwrap();
            panic!("simulated provider panic while holding the credential lock");
        });
        assert!(poisoner.join().is_err());
        assert!(credential_lock().is_ok());
    }

    #[test]
    fn account_keys_are_eight_lowercase_hex_and_never_collide() {
        let mut data = AccountsStoreData::default();
        for _ in 0..30 {
            let key = new_account_key(&data).unwrap();
            assert_eq!(key.len(), 8);
            assert_ne!(key, LEGACY_ACCOUNT_KEY);
            assert!(is_valid_account_key(&key));
            assert!(!data.has_key(&key));
            data.google_accounts.push(StoredAccount {
                key,
                account_id: None,
                label: None,
                refresh_token: "t".into(),
                client_id: None,
                client_secret: None,
                migrated_from_sha256: None,
            });
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn migration_leaves_legacy_file_unchanged_and_stores_sha256_only() {
        let dir = temp_dir("migrate-once");
        let store = SecureStore::with_codec(&dir, passthrough, passthrough);
        store.save(&legacy_fixture()).unwrap();
        let legacy_before = std::fs::read(store.legacy_path()).unwrap();

        let migrated = store.load_accounts().unwrap();
        let legacy_after = std::fs::read(store.legacy_path()).unwrap();
        assert_eq!(legacy_before, legacy_after);
        assert!(store.accounts_path().exists());

        assert_eq!(migrated.microsoft_accounts.len(), 1);
        assert_eq!(migrated.microsoft_accounts[0].key, LEGACY_ACCOUNT_KEY);
        assert_eq!(
            migrated.microsoft_accounts[0]
                .migrated_from_sha256
                .as_deref(),
            Some(sha256_hex("ms-old-token").as_str())
        );
        assert_eq!(migrated.google_accounts.len(), 1);
        assert_eq!(migrated.google_accounts[0].key, LEGACY_ACCOUNT_KEY);
        assert_eq!(
            migrated.google_accounts[0].migrated_from_sha256.as_deref(),
            Some(sha256_hex("g-old-token").as_str())
        );
        assert_eq!(migrated.ics.len(), 1);
        assert_eq!(
            migrated.ics[0].migrated_from_sha256.as_deref(),
            Some(sha256_hex("https://example.com/a.ics").as_str())
        );

        // Saving new accounts never touches credentials.dpapi.
        let mut updated = migrated;
        updated.google_accounts.push(StoredAccount {
            key: "a1b2c3d4".into(),
            account_id: Some("second@example.com".into()),
            label: Some("second@example.com".into()),
            refresh_token: "g-second".into(),
            client_id: None,
            client_secret: None,
            migrated_from_sha256: None,
        });
        store.save_accounts(&updated).unwrap();
        assert_eq!(std::fs::read(store.legacy_path()).unwrap(), legacy_before);

        // Interrupted migration (accounts.dpapi removed) repeats with the same "legacy" keys.
        std::fs::remove_file(store.accounts_path()).unwrap();
        let repeated = store.load_accounts().unwrap();
        assert_eq!(repeated.microsoft_accounts[0].key, LEGACY_ACCOUNT_KEY);
        assert_eq!(repeated.google_accounts[0].key, LEGACY_ACCOUNT_KEY);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn missing_legacy_writes_empty_accounts_and_unreadable_legacy_writes_nothing() {
        let dir = temp_dir("missing-and-unreadable");
        let store = SecureStore::with_codec(&dir, passthrough, passthrough);
        let empty = store.load_accounts().unwrap();
        assert!(empty.is_empty());
        assert!(store.accounts_path().exists());

        // Corrupt legacy file: accounts.dpapi must NOT be created until start_over.
        std::fs::remove_file(store.accounts_path()).unwrap();
        std::fs::write(store.legacy_path(), b"not-json").unwrap();
        assert!(matches!(
            store.load_accounts(),
            Err(StoreError::Corrupted { legacy: true, .. })
        ));
        assert!(!store.accounts_path().exists());

        // Decrypt failure on legacy file: accounts.dpapi must NOT be created.
        let failing = SecureStore::with_codec(&dir, passthrough, always_fail_decrypt);
        assert!(matches!(
            failing.load_accounts(),
            Err(StoreError::DecryptFailed { legacy: true, .. })
        ));
        assert!(!failing.accounts_path().exists());

        // start_over renames corrupted legacy and writes empty accounts.dpapi.
        let outcome = store.start_over(false).unwrap();
        assert_eq!(outcome.set_aside_files.len(), 1);
        assert!(outcome.set_aside_files[0].starts_with("credentials-unreadable-"));
        assert!(store.accounts_path().exists());
        assert!(store.load_accounts().unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn unreadable_accounts_file_never_remigrates_and_start_over_is_two_step() {
        let dir = temp_dir("accounts-corrupt");
        let store = SecureStore::with_codec(&dir, passthrough, passthrough);
        store.save(&legacy_fixture()).unwrap();
        std::fs::write(store.accounts_path(), b"{broken").unwrap();

        assert!(matches!(
            store.load_accounts(),
            Err(StoreError::Corrupted { legacy: false, .. })
        ));
        // Decrypt failure on accounts.dpapi returns DecryptFailed { legacy: false }.
        let failing = SecureStore::with_codec(&dir, passthrough, always_fail_decrypt);
        assert!(matches!(
            failing.load_accounts(),
            Err(StoreError::DecryptFailed { legacy: false, .. })
        ));
        // If legacy also fails to decrypt and rename is not yet allowed, start_over stops cleanly.
        assert!(matches!(
            failing.start_over(false),
            Err(StoreError::DecryptFailed { legacy: true, .. })
        ));
        assert!(store.legacy_path().exists());
        assert!(store.accounts_path().exists());

        // When allowed, start_over clears readable legacy and sets accounts.dpapi aside.
        let outcome = store.start_over(true).unwrap();
        assert_eq!(outcome.set_aside_files.len(), 1);
        assert!(outcome.set_aside_files[0].starts_with("accounts-unreadable-"));
        assert!(store.load().unwrap().is_empty());
        assert!(store.load_accounts().unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn clearing_migrated_legacy_entry_checks_sha256_before_modifying() {
        let dir = temp_dir("sha256-clear");
        let store = SecureStore::with_codec(&dir, passthrough, passthrough);
        store.save(&legacy_fixture()).unwrap();
        let migrated = store.load_accounts().unwrap();
        let ms_hash = migrated.microsoft_accounts[0]
            .migrated_from_sha256
            .clone()
            .unwrap();
        let ics_hash = migrated.ics[0].migrated_from_sha256.clone().unwrap();

        // Matching hash clears only that entry.
        store
            .clear_migrated_legacy_account(RefreshProvider::Microsoft, &ms_hash)
            .unwrap();
        let after = store.load().unwrap();
        assert!(after.microsoft_refresh_token.is_none());
        assert!(after.google_refresh_token.is_some());

        // Simulate older build replacing the Google token after downgrade.
        let mut downgraded = after;
        downgraded.google_refresh_token = Some("g-replaced-by-old-build".into());
        store.save(&downgraded).unwrap();
        let old_hash = migrated.google_accounts[0]
            .migrated_from_sha256
            .clone()
            .unwrap();
        store
            .clear_migrated_legacy_account(RefreshProvider::Google, &old_hash)
            .unwrap();
        assert_eq!(
            store.load().unwrap().google_refresh_token.as_deref(),
            Some("g-replaced-by-old-build")
        );

        // Matching ICS hash removes only that feed.
        store.clear_migrated_legacy_ics("ics:1", &ics_hash).unwrap();
        assert!(store.load().unwrap().ics.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_matches_provider_and_key_and_drops_removed_account() {
        let mut stored = AccountsStoreData {
            microsoft_accounts: vec![StoredAccount {
                key: "1111aaaa".into(),
                account_id: Some("ms-1".into()),
                label: Some("a@work.com".into()),
                refresh_token: "ms-old".into(),
                client_id: None,
                client_secret: None,
                migrated_from_sha256: None,
            }],
            google_accounts: vec![
                StoredAccount {
                    key: "2222bbbb".into(),
                    account_id: Some("a@gmail.com".into()),
                    label: Some("a@gmail.com".into()),
                    refresh_token: "g-old-1".into(),
                    client_id: None,
                    client_secret: None,
                    migrated_from_sha256: None,
                },
                StoredAccount {
                    key: "3333cccc".into(),
                    account_id: Some("b@gmail.com".into()),
                    label: Some("b@gmail.com".into()),
                    refresh_token: "g-old-2".into(),
                    client_id: None,
                    client_secret: None,
                    migrated_from_sha256: None,
                },
            ],
            ics: Vec::new(),
        };

        assert!(merge_rotated_token(
            &mut stored,
            RefreshProvider::Google,
            "2222bbbb",
            "g-old-1",
            "g-new-1"
        ));
        assert_eq!(stored.google_accounts[0].refresh_token, "g-new-1");
        assert_eq!(stored.google_accounts[1].refresh_token, "g-old-2");
        assert!(!merge_rotated_token(
            &mut stored,
            RefreshProvider::Google,
            "deadbeef",
            "g-old-1",
            "g-new"
        ));
        assert!(!merge_rotated_token(
            &mut stored,
            RefreshProvider::Google,
            "2222bbbb",
            "g-old-1",
            "g-stale"
        ));
        assert_eq!(stored.google_accounts[0].refresh_token, "g-new-1");
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_round_trip_and_rotation_persist_on_windows() {
        let dir = temp_dir("dpapi-rotation");
        let store = SecureStore::new(&dir);
        store.save(&legacy_fixture()).unwrap();
        let migrated = store.load_accounts().unwrap();
        assert!(save_rotated_token(
            &store,
            RefreshProvider::Microsoft,
            LEGACY_ACCOUNT_KEY,
            "ms-old-token",
            "ms-new-token"
        )
        .unwrap());
        let reloaded = store.load_accounts().unwrap();
        assert_eq!(reloaded.microsoft_accounts[0].refresh_token, "ms-new-token");
        assert_eq!(
            reloaded.google_accounts[0].refresh_token,
            migrated.google_accounts[0].refresh_token
        );
        // Legacy file remains untouched by rotation.
        assert_eq!(
            store.load().unwrap().microsoft_refresh_token.as_deref(),
            Some("ms-old-token")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
