//! Multi-account controller types, card ID parsing, and view-model helpers (ADR 0018).

use crate::{CalendarSourceItem, LegacyAddPromptData, StorageCardData};
use lightcal::calendars::account::{AccountState, LoadedAccount};
use lightcal::calendars::StorageIssue;
use lightcal::i18n::multi_account_text;
use lightcal::preferences::LocaleCode;
use lightcal::secure_store::RefreshProvider;
use slint::{ModelRc, VecModel};

/// Inline card-scoped notice that persists across collapsed states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CardInlineNotice {
    /// Quiet teal check confirmation ("This account was already connected. Access has been updated.").
    DuplicateUpdated,
    /// Amber strip with `Try again` ("A different account was chosen.").
    DifferentAccount,
    /// Amber strip with `Try again` ("This account is already connected on another card.").
    AlreadyOnOtherCard,
    /// Amber strip with `Try again` (calendar request failed after sign-in).
    CalendarRequestFailed,
    /// Amber strip with `Try again` (account has no primary/default calendar).
    NoCalendarToRead,
    /// Accent inline confirmation with `Keep` / `Cancel` for an ID-less legacy card.
    LegacyConfirm { address: String },
}

/// Pending sign-in payload held in memory while the user decides `Keep` or `Cancel`
/// for an expired ID-less `legacy` card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingLegacyConfirm {
    pub(crate) provider: RefreshProvider,
    pub(crate) key: String,
    pub(crate) refresh_token: String,
    pub(crate) client_id: Option<String>,
    pub(crate) client_secret: Option<String>,
    pub(crate) account_id: String,
    pub(crate) label: Option<String>,
}

/// In-memory state for one connected Outlook or Google account card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AccountEntry {
    pub(crate) provider: RefreshProvider,
    pub(crate) key: String,
    pub(crate) account_id: Option<String>,
    pub(crate) label: Option<String>,
    pub(crate) state: AccountState,
    pub(crate) error: String,
    pub(crate) skipped: usize,
    pub(crate) client_id: Option<String>,
    pub(crate) client_secret: Option<String>,
    pub(crate) inline_notice: Option<CardInlineNotice>,
    /// Set to `true` after `Keep` on an ID-less legacy card; cleared after the first
    /// successful load prunes stale calendar IDs belonging to the previous account.
    pub(crate) prune_missing_once: bool,
}

impl AccountEntry {
    pub(crate) fn card_id(&self) -> String {
        self.provider.card_id(&self.key)
    }

    pub(crate) fn calendar_prefix(&self) -> String {
        self.provider.calendar_key_prefix(&self.key)
    }

    pub(crate) fn is_expired_without_id(&self) -> bool {
        self.account_id.is_none() && matches!(self.state, AccountState::NeedsSignIn)
    }

    pub(crate) fn from_loaded(loaded: LoadedAccount, prev: Option<&AccountEntry>) -> Self {
        let keep_notice = prev.and_then(|p| match p.inline_notice {
            Some(CardInlineNotice::LegacyConfirm { .. })
            | Some(CardInlineNotice::DuplicateUpdated) => p.inline_notice.clone(),
            _ => None,
        });
        Self {
            provider: loaded.provider,
            key: loaded.key,
            account_id: loaded.account_id,
            label: loaded.label,
            state: loaded.state,
            error: loaded.error,
            skipped: loaded.skipped,
            client_id: loaded.client_id,
            client_secret: loaded.client_secret,
            inline_notice: keep_notice,
            prune_missing_once: prev.is_some_and(|p| p.prune_missing_once),
        }
    }
}

/// Encrypted storage `Start over` UI state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum StorageStartOver {
    #[default]
    Idle,
    Asking,
    Running,
    Done(Vec<String>),
    Failed(StorageIssue),
}

/// Strictly parses an `account:outlook:{key}` or `account:google:{key}` card ID.
/// Never matches calendar source IDs (`google:...`, `graph:...`, `ics:...`).
pub(crate) fn parse_account_card_id(card_id: &str) -> Option<(RefreshProvider, &str)> {
    if let Some(key) = card_id.strip_prefix("account:outlook:") {
        return (!key.is_empty() && !key.contains(':'))
            .then_some((RefreshProvider::Microsoft, key));
    }
    if let Some(key) = card_id.strip_prefix("account:google:") {
        return (!key.is_empty() && !key.contains(':')).then_some((RefreshProvider::Google, key));
    }
    None
}

/// Returns the calendar sources belonging to a specific `(provider, key)` account.
pub(crate) fn sources_for_account(
    items: &[CalendarSourceItem],
    provider: RefreshProvider,
    key: &str,
) -> Vec<CalendarSourceItem> {
    let prefix = provider.calendar_key_prefix(key);
    items
        .iter()
        .filter(|item| item.id.starts_with(&prefix))
        .cloned()
        .collect()
}

/// Default collapse policy from the approved Stage 0 design:
/// 1–2 cards stay expanded; 3+ cards default to collapsed unless toggled manually.
pub(crate) fn resolve_card_collapsed(
    card_id: &str,
    total_cards: usize,
    manual_expanded: &std::collections::BTreeMap<String, bool>,
) -> bool {
    if let Some(&expanded) = manual_expanded.get(card_id) {
        return !expanded;
    }
    total_cards >= 3
}

/// Builds the `StorageCardData` view model for `Settings › Accounts`.
pub(crate) fn build_storage_card(
    locale: LocaleCode,
    macos: bool,
    issue: Option<&StorageIssue>,
    decrypt_failures: u32,
    start_over: &StorageStartOver,
) -> StorageCardData {
    let text = multi_account_text(locale);
    let base = StorageCardData {
        visible: false,
        name: if macos {
            text.storage_title_mac
        } else {
            text.storage_title_win
        }
        .into(),
        sub: if macos {
            text.storage_sub_mac
        } else {
            text.storage_sub_win
        }
        .into(),
        severity: 1,
        head: "".into(),
        body: "".into(),
        files: ModelRc::default(),
        can_try_now: false,
        can_start_over: false,
        confirming: false,
        running: false,
        can_show_folder: false,
        can_ok: false,
        try_now_label: text.try_now.into(),
        start_over_label: text.start_over.into(),
        cancel_label: lightcal::i18n::settings_text(locale).cancel.into(),
        show_folder_label: text.show_in_folder.into(),
        ok_label: text.ok.into(),
        note_text: if macos {
            "".into()
        } else {
            text.local_still_works_note.into()
        },
    };

    if let StorageStartOver::Done(files) = start_over {
        let model_files: Vec<slint::SharedString> =
            files.iter().map(|f| f.as_str().into()).collect();
        return StorageCardData {
            visible: true,
            sub: "".into(),
            severity: 3,
            head: text.storage_done_head.into(),
            body: if macos {
                text.storage_done_body_mac
            } else {
                text.storage_done_body_win
            }
            .into(),
            files: ModelRc::new(VecModel::from(model_files)),
            can_show_folder: !macos && !files.is_empty(),
            can_ok: true,
            note_text: "".into(),
            ..base
        };
    }

    let Some(issue) = issue else {
        return base;
    };

    if matches!(start_over, StorageStartOver::Running) {
        return StorageCardData {
            visible: true,
            severity: 1,
            head: text.storage_read_failed_head.into(),
            body: "".into(),
            running: true,
            ..base
        };
    }

    if matches!(start_over, StorageStartOver::Asking) {
        return StorageCardData {
            visible: true,
            severity: 2,
            head: text.storage_confirm_head.into(),
            body: if macos {
                text.storage_confirm_body_mac
            } else {
                text.storage_confirm_body_win
            }
            .into(),
            confirming: true,
            ..base
        };
    }

    let shown_issue = match start_over {
        StorageStartOver::Failed(err) => err,
        _ => issue,
    };
    let start_over_failed = matches!(start_over, StorageStartOver::Failed(_));
    let is_legacy = matches!(
        shown_issue,
        StorageIssue::ReadFailed { legacy: true, .. }
            | StorageIssue::DecryptFailed { legacy: true, .. }
            | StorageIssue::Corrupted { legacy: true, .. }
    );
    let sub: slint::SharedString = if is_legacy && !macos {
        text.storage_sub_win
            .replace("accounts.dpapi", "credentials.dpapi")
            .into()
    } else {
        base.sub.clone()
    };

    match shown_issue {
        StorageIssue::ReadFailed { legacy, .. } => {
            let (head, body) = if *legacy && !start_over_failed {
                (
                    text.storage_pending_head,
                    if macos {
                        text.storage_pending_body_mac
                    } else {
                        text.storage_pending_body_win
                    },
                )
            } else {
                (text.storage_read_failed_head, text.storage_read_failed_body)
            };
            StorageCardData {
                visible: true,
                sub,
                severity: 1,
                head: head.into(),
                body: body.into(),
                can_try_now: true,
                ..base
            }
        }
        StorageIssue::DecryptFailed { legacy, .. } => {
            let can_start_over = decrypt_failures >= 2;
            let (head, body) = if *legacy && !can_start_over && !start_over_failed {
                (
                    text.storage_pending_head,
                    if macos {
                        text.storage_pending_body_mac
                    } else {
                        text.storage_pending_body_win
                    },
                )
            } else if can_start_over {
                (
                    text.storage_decrypt_2_head,
                    if macos {
                        text.storage_decrypt_2_body_mac
                    } else {
                        text.storage_decrypt_2_body_win
                    },
                )
            } else {
                (
                    text.storage_decrypt_1_head,
                    if macos {
                        text.storage_decrypt_1_body_mac
                    } else {
                        text.storage_decrypt_1_body_win
                    },
                )
            };
            StorageCardData {
                visible: true,
                sub,
                severity: if can_start_over { 2 } else { 1 },
                head: head.into(),
                body: body.into(),
                can_try_now: true,
                can_start_over,
                ..base
            }
        }
        StorageIssue::Corrupted { legacy, .. } => StorageCardData {
            visible: true,
            sub,
            severity: 2,
            head: if *legacy && !start_over_failed {
                text.storage_pending_head
            } else {
                text.storage_corrupt_head
            }
            .into(),
            body: if macos {
                text.storage_corrupt_body_mac
            } else {
                text.storage_corrupt_body_win
            }
            .into(),
            can_try_now: start_over_failed,
            can_start_over: true,
            ..base
        },
    }
}

/// Builds the inline prompt shown in Add an account when an expired ID-less legacy account exists.
pub(crate) fn build_legacy_add_prompt(
    locale: LocaleCode,
    pending: Option<RefreshProvider>,
) -> LegacyAddPromptData {
    let text = multi_account_text(locale);
    match pending {
        Some(provider) => LegacyAddPromptData {
            visible: true,
            title: match provider {
                RefreshProvider::Google => text.legacy_prompt_google_title,
                RefreshProvider::Microsoft => text.legacy_prompt_outlook_title,
            }
            .into(),
            desc: text.legacy_prompt_desc.into(),
            reconnect_label: text.reconnect.into(),
            add_another_label: text.add_another.into(),
            cancel_label: lightcal::i18n::settings_text(locale).cancel.into(),
        },
        None => LegacyAddPromptData::default(),
    }
}
