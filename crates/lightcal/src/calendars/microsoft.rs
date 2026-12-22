//! Microsoft Graph delegated read-only Calendar API and desktop PKCE sign-in.
use super::account::{AccountIdentity, AccountState, AuthTokens, IdentityError};
use super::{random_key, range};
use crate::{
    platform::{ProviderSnapshot, ProviderStatus},
    secure_store::{RefreshProvider, SecureStore, StoredAccount},
};
use base64::Engine;
use calendar_core::{CalendarOccurrence, CalendarSource, LocalDate};
use chrono::{Datelike, Timelike};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    time::{Duration, Instant},
};

const TOKEN_URL: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/token";
const SCOPES: &str = "https://graph.microsoft.com/Calendars.Read offline_access";
const CALLBACK_PATH: &str = "/lightcalendar/oauth/microsoft";

fn callback_listener(port: u16) -> Result<TcpListener, String> {
    let socket = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )
    .map_err(|_| "Could not create sign-in socket")?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{
            setsockopt, SOCKET_ERROR, SOL_SOCKET, SO_EXCLUSIVEADDRUSE,
        };
        let enabled = 1i32;
        // Must be applied before bind. A competing SO_REUSEADDR socket must not share this endpoint.
        let result = unsafe {
            setsockopt(
                socket.as_raw_socket() as usize,
                SOL_SOCKET,
                SO_EXCLUSIVEADDRUSE,
                (&enabled as *const i32).cast(),
                std::mem::size_of_val(&enabled) as i32,
            )
        };
        if result == SOCKET_ERROR {
            return Err("Could not reserve an exclusive Windows sign-in socket".into());
        }
    }
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    socket
        .bind(&address.into())
        .map_err(|_| "Could not bind local sign-in callback")?;
    socket
        .listen(8)
        .map_err(|_| "Could not listen for sign-in callback")?;
    let listener: TcpListener = socket.into();
    listener
        .set_nonblocking(true)
        .map_err(|_| "Could not configure sign-in callback")?;
    Ok(listener)
}

pub fn valid_client_id(raw: &str) -> bool {
    raw.len() == 36
        && raw.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

pub fn connect(client_id: &str, open_browser: impl FnOnce(String)) -> Result<AuthTokens, String> {
    connect_with_timeout(client_id, Duration::from_secs(180), open_browser)
}

fn connect_with_timeout(
    client_id: &str,
    timeout: Duration,
    open_browser: impl FnOnce(String),
) -> Result<AuthTokens, String> {
    if !valid_client_id(client_id) {
        return Err("Configure a Microsoft Entra Desktop app Client ID first (see provider setup documentation)".into());
    }
    // Entra registers the URI without a port. A desktop client ignores the port,
    // so the listener uses a free port instead of requiring 127.0.0.1:80.
    let listener =
        callback_listener(0).map_err(|_| "Could not listen for Microsoft sign-in".to_string())?;
    let port = listener
        .local_addr()
        .map_err(|_| "Could not configure sign-in port")?
        .port();
    let redirect = format!("http://localhost:{port}{CALLBACK_PATH}");
    let verifier = random_key()?;
    let state = random_key()?;
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(Sha256::digest(verifier.as_bytes()));
    let mut auth =
        url::Url::parse("https://login.microsoftonline.com/common/oauth2/v2.0/authorize").unwrap();
    auth.query_pairs_mut().extend_pairs([
        ("client_id", client_id),
        ("response_type", "code"),
        ("redirect_uri", redirect.as_str()),
        ("response_mode", "query"),
        ("scope", SCOPES),
        ("state", state.as_str()),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("prompt", "select_account"),
    ]);
    open_browser(auth.into());
    let deadline = Instant::now() + timeout;
    let code = loop {
        if Instant::now() >= deadline {
            return Err("Microsoft sign-in timed out; try connecting again".into());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                // An accepted socket can inherit the listener's non-blocking flag on Windows.
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                if BufReader::new((&mut stream).take(8192))
                    .read_line(&mut line)
                    .is_err()
                {
                    continue;
                }
                let outcome = handle_callback_line(&line, &state, &mut stream);
                super::close_callback_stream(&mut stream);
                match outcome {
                    Some(Ok(code)) => break code,
                    Some(Err(error)) => return Err(error),
                    None => {}
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100))
            }
            Err(_) => return Err("Local sign-in callback failed".into()),
        }
    };
    let response = crate::net::post_form(
        TOKEN_URL,
        &[
            ("client_id", client_id),
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &redirect),
            ("code_verifier", &verifier),
            ("scope", SCOPES),
        ],
    )?;
    let refresh_token = response["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
        .ok_or_else(|| {
            "Microsoft did not grant offline calendar access; reconnect and consent".to_string()
        })?;
    let access_token = response["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
        .ok_or_else(|| "Microsoft returned no calendar access token".to_string())?;
    Ok(AuthTokens {
        access_token,
        refresh_token,
    })
}

/// Extracts account identity from Microsoft Graph `/me/calendars` items.
pub fn extract_identity(calendars: &[Value]) -> Result<AccountIdentity, IdentityError> {
    let default = calendars
        .iter()
        .find(|calendar| calendar["isDefaultCalendar"].as_bool() == Some(true))
        .ok_or(IdentityError::NoCalendarToRead)?;
    let id = default["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or(IdentityError::NoCalendarToRead)?;
    let label = default["owner"]["address"]
        .as_str()
        .filter(|address| !address.is_empty())
        .map(str::to_string);
    Ok(AccountIdentity {
        account_id: id.to_string(),
        label,
    })
}

/// Reads the signed-in Microsoft account's default calendar ID without any extra OAuth scope.
pub fn fetch_identity(access_token: &str) -> Result<AccountIdentity, IdentityError> {
    let mut state = AccountState::Connecting;
    let calendars = graph_pages(
        "https://graph.microsoft.com/v1.0/me/calendars?$top=100",
        access_token,
        &mut state,
    )
    .map_err(IdentityError::CalendarRequestFailed)?;
    extract_identity(&calendars)
}

fn handle_callback_line(
    line: &str,
    expected_state: &str,
    mut out: impl Write,
) -> Option<Result<String, String>> {
    let result = callback_code(line, expected_state);
    let success = result.as_ref().is_ok_and(|code| code.is_some());
    let body = if success {
        "Authorization response received. Return to Lightcal to see the connection result."
    } else {
        "Sign-in callback rejected. Return to Lightcal or finish sign-in in the original browser tab."
    };
    let response = format!("HTTP/1.1 {}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", if success { "200 OK" } else { "400 Bad Request" }, body.len(), body);
    let _ = out.write_all(response.as_bytes());
    match result {
        Ok(Some(code)) => Some(Ok(code)),
        Err(error) if error == "Microsoft sign-in was cancelled" => Some(Err(error)),
        _ => None,
    }
}

fn callback_code(line: &str, expected_state: &str) -> Result<Option<String>, String> {
    let mut parts = line.split_whitespace();
    if parts.next() != Some("GET") {
        return Ok(None);
    }
    let target = parts.next().ok_or("Invalid sign-in callback")?;
    if target.split('?').next() != Some(CALLBACK_PATH) {
        return Ok(None);
    }
    let callback = url::Url::parse(&format!("http://localhost{target}"))
        .map_err(|_| "Invalid sign-in callback")?;
    if callback.path() != CALLBACK_PATH || callback.fragment().is_some() {
        return Ok(None);
    }
    let params: Vec<_> = callback.query_pairs().collect();
    if params
        .iter()
        .any(|(key, _)| key == "access_token" || key == "id_token")
    {
        return Err("Unexpected token in authorization-code callback".into());
    }
    let states: Vec<_> = params.iter().filter(|(key, _)| key == "state").collect();
    if states.len() != 1
        || states[0].1.len() != expected_state.len()
        || states[0]
            .1
            .bytes()
            .zip(expected_state.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            != 0
    {
        return Err("Invalid sign-in state".into());
    }
    if params.iter().any(|(key, _)| key == "error") {
        return Err("Microsoft sign-in was cancelled".into());
    }
    let codes: Vec<_> = params.iter().filter(|(key, _)| key == "code").collect();
    if codes.len() != 1 || codes[0].1.is_empty() {
        return Err("Microsoft returned no authorization code".into());
    }
    Ok(Some(codes[0].1.to_string()))
}

fn graph_pages(raw: &str, token: &str, account: &mut AccountState) -> Result<Vec<Value>, String> {
    let mut next = Some(raw.to_string());
    let mut items = Vec::new();
    for _ in 0..100 {
        let Some(current) = next.take() else {
            return Ok(items);
        };
        let url = crate::net::https_url(&current)?;
        if url.host_str() != Some("graph.microsoft.com")
            || url.port().is_some()
            || !url.path().starts_with("/v1.0/")
        {
            return Err("Rejected an unexpected Microsoft Graph page address".into());
        }
        let (status, bytes) = crate::net::get_with_headers(
            &current,
            Some(token),
            &[("Prefer", "outlook.timezone=\"UTC\"")],
            8 * 1024 * 1024,
        )?;
        if status == 401 {
            *account = AccountState::NeedsSignIn;
        }
        if status != 200 {
            return Err(format!(
                "Microsoft calendar request failed (HTTP {status}); reconnect for expired consent"
            ));
        }
        let page: Value =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid Microsoft calendar response")?;
        items.extend(
            page["value"]
                .as_array()
                .ok_or("Microsoft response has no calendar items")?
                .iter()
                .cloned(),
        );
        if items.len() > 50_000 {
            return Err("Microsoft calendar response exceeded the supported event limit".into());
        }
        next = page["@odata.nextLink"].as_str().map(String::from);
    }
    Err("Microsoft calendar pagination exceeded the supported limit".into())
}

pub struct MicrosoftQuery {
    pub snapshot: ProviderSnapshot,
    pub discovered_identity: Option<AccountIdentity>,
    pub skipped: usize,
}

#[allow(clippy::too_many_arguments)]
pub fn query(
    anchor: LocalDate,
    client_id: &str,
    selected: &BTreeSet<String>,
    stored: &StoredAccount,
    store: &SecureStore,
    account: &mut AccountState,
    _locale: crate::preferences::LocaleCode,
) -> Result<MicrosoftQuery, String> {
    let client_id = stored.client_id.as_deref().unwrap_or(client_id);
    if !valid_client_id(client_id) {
        return Err("Set the Microsoft Desktop app Client ID before refreshing".into());
    }
    let refresh = stored.refresh_token.as_str();
    let response = crate::net::post_form_detailed(
        TOKEN_URL,
        &[
            ("client_id", client_id),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh),
            ("scope", SCOPES),
        ],
    )
    .map_err(|error| {
        if matches!(error, crate::net::AuthenticationError::SignInRequired) {
            *account = AccountState::NeedsSignIn;
        }
        error.message()
    })?;
    let token = response["access_token"]
        .as_str()
        .ok_or("Microsoft returned no calendar access token")?;
    if let Some(rotated) = response["refresh_token"].as_str() {
        // Lock only for this local write; skipped if the account was disconnected meanwhile.
        crate::secure_store::save_rotated_token(
            store,
            RefreshProvider::Microsoft,
            &stored.key,
            refresh,
            rotated,
        )
        .map_err(String::from)?;
    }
    *account = AccountState::Connected { label: None };
    let calendars = graph_pages(
        "https://graph.microsoft.com/v1.0/me/calendars?$top=100",
        token,
        account,
    )?;
    let discovered_identity = extract_identity(&calendars).ok();
    let owner = discovered_identity
        .as_ref()
        .and_then(|id| id.label.clone())
        .or_else(|| stored.label.clone());
    if let AccountState::Connected { label } = account {
        *label = owner.clone();
    }
    let account_label = owner.unwrap_or_else(|| "Outlook".to_string());
    let (from, to) = range(anchor);
    let mut result = ProviderSnapshot {
        status: ProviderStatus::Available,
        sources: Vec::new(),
        occurrences: Vec::new(),
    };
    let mut errors: Vec<String> = Vec::new();
    let mut total_skipped = 0;
    for calendar in calendars {
        let remote_id = calendar["id"]
            .as_str()
            .ok_or("Microsoft returned a calendar without an ID")?;
        let id = format!("graph:{}:{remote_id}", stored.key);
        let color = calendar["hexColor"]
            .as_str()
            .filter(|s| {
                s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
            })
            .unwrap_or("#008573");
        result.sources.push(CalendarSource {
            id: id.clone(),
            name: calendar["name"].as_str().unwrap_or("Outlook").into(),
            account_label: account_label.clone(),
            color_hex: color.into(),
        });
        if !selected.contains(&id) {
            continue;
        }
        let mut uri = url::Url::parse("https://graph.microsoft.com/v1.0/me/calendars/").unwrap();
        uri.path_segments_mut()
            .map_err(|_| "Invalid Graph path")?
            .pop_if_empty()
            .push(remote_id)
            .push("calendarView");
        uri.query_pairs_mut()
            .append_pair(
                "startDateTime",
                &format!(
                    "{:04}-{:02}-{:02}T00:00:00Z",
                    from.year, from.month, from.day
                ),
            )
            .append_pair(
                "endDateTime",
                &format!("{:04}-{:02}-{:02}T00:00:00Z", to.year, to.month, to.day),
            )
            .append_pair("$top", "1000");
        let outcome = graph_pages(uri.as_str(), token, account);
        let hard = matches!(account, AccountState::NeedsSignIn);
        let name = calendar["name"].as_str().unwrap_or("Outlook");
        let skipped = merge_calendar(&mut result, &mut errors, outcome, name, &id, color, hard)?;
        if skipped > 0 {
            total_skipped += skipped;
            // The UI translates this cached diagnostic at presentation time.
            errors.push(super::skipped_events_note(
                crate::preferences::LocaleCode::En,
                name,
                skipped,
            ));
        }
    }
    if !errors.is_empty() {
        result.status = ProviderStatus::ProviderUnavailable(errors.join("\n"));
    }
    Ok(MicrosoftQuery {
        snapshot: result,
        discovered_identity,
        skipped: total_skipped,
    })
}

/// Returns the readable events of one calendar and how many were skipped as unparsable.
fn collect_events(
    events: Vec<Value>,
    source: &str,
    color: &str,
) -> (Vec<CalendarOccurrence>, usize) {
    let mut occurrences = Vec::new();
    let mut skipped = 0;
    for event in events {
        if event["isCancelled"].as_bool() == Some(true) {
            continue;
        }
        match parse_event(&event, source, color) {
            Ok(occurrence) => occurrences.push(occurrence),
            Err(_) => skipped += 1,
        }
    }
    (occurrences, skipped)
}

/// Provider wrapper over the shared merge; returns how many events were unreadable.
fn merge_calendar(
    result: &mut ProviderSnapshot,
    errors: &mut Vec<String>,
    outcome: Result<Vec<Value>, String>,
    name: &str,
    source: &str,
    color: &str,
    hard: bool,
) -> Result<usize, String> {
    let outcome = outcome.map(|events| collect_events(events, source, color));
    super::merge_calendar(result, errors, outcome, name, hard)
}

fn graph_datetime(value: &Value) -> Result<chrono::DateTime<chrono::Utc>, String> {
    let raw = value["dateTime"]
        .as_str()
        .ok_or("Microsoft event has no date/time")?;
    if let Ok(date) = chrono::DateTime::parse_from_rfc3339(raw) {
        return Ok(date.with_timezone(&chrono::Utc));
    }
    if value["timeZone"].as_str() != Some("UTC") {
        return Err("Microsoft returned an unsupported event timezone".into());
    }
    chrono::DateTime::parse_from_rfc3339(&format!("{raw}Z"))
        .map(|d| d.with_timezone(&chrono::Utc))
        .map_err(|_| "Microsoft event has an invalid date/time".into())
}

fn parse_event(event: &Value, source: &str, color: &str) -> Result<CalendarOccurrence, String> {
    let start = graph_datetime(&event["start"])?;
    let end = graph_datetime(&event["end"])?;
    if end < start {
        return Err("Microsoft event ends before its start".into());
    }
    let all_day = event["isAllDay"].as_bool().unwrap_or(false);
    // Graph all-day dates are calendar-local dates; preserve them before local conversion.
    let date = |dt: chrono::NaiveDate| {
        LocalDate::new(dt.year(), dt.month() as u8, dt.day() as u8)
            .ok_or_else(|| "Event date is outside supported range".to_string())
    };
    let original_zone = event["originalStartTimeZone"].as_str().unwrap_or("UTC");
    let start_date = date(if all_day {
        crate::platform::windows::timezone::calendar_date(start, original_zone)?
    } else {
        start.with_timezone(&chrono::Local).date_naive()
    })?;
    let end_local = end.with_timezone(&chrono::Local);
    let end_date = date(if all_day {
        crate::platform::windows::timezone::calendar_date(
            end,
            event["originalEndTimeZone"]
                .as_str()
                .unwrap_or(original_zone),
        )?
    } else {
        end_local.date_naive()
    })?;
    let end_exclusive =
        if all_day || (end_local.time() == chrono::NaiveTime::MIN && end_date > start_date) {
            end_date
        } else {
            end_date.add_days(1)
        }
        .max(start_date.add_days(1));
    Ok(CalendarOccurrence {
        source_id: source.into(),
        event_id: event["id"]
            .as_str()
            .ok_or("Microsoft event has no ID")?
            .into(),
        color_hex: color.into(),
        start_date,
        end_date_exclusive: end_exclusive,
        is_all_day: all_day,
        title: event["subject"].as_str().unwrap_or("").into(),
        time_label: if all_day {
            String::new()
        } else {
            format!(
                "{:02}:{:02}",
                start.with_timezone(&chrono::Local).hour(),
                start.with_timezone(&chrono::Local).minute()
            )
        },
        start_minutes: (!all_day)
            .then(|| super::wall_minutes(start.with_timezone(&chrono::Local).naive_local()))
            .flatten(),
        end_minutes: (!all_day)
            .then(|| super::wall_minutes(end_local.naive_local()))
            .flatten(),
        location: super::optional_text(event["location"]["displayName"].as_str()),
        web_link: super::event_link(event["webLink"].as_str()),
        note: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    #[test]
    fn desktop_callback_uses_registered_path_and_cancellation_never_reaches_token_exchange() {
        let mut responder = None;
        let mut sandbox_blocked = false;
        let result = connect_with_timeout(
            "00000000-0000-0000-0000-000000000000",
            // Short enough that the sandboxed path, which waits for the timeout, stays quick;
            // long enough that a busy CI runner still delivers the callback first.
            Duration::from_secs(3),
            |raw| {
                let auth = url::Url::parse(&raw).unwrap();
                let params = auth.query_pairs().collect::<BTreeMap<_, _>>();
                let redirect_raw = params.get("redirect_uri").unwrap().to_string();
                let redirect = url::Url::parse(&redirect_raw).unwrap();
                assert_eq!(redirect.scheme(), "http");
                assert_eq!(redirect.host_str(), Some("localhost"));
                assert_eq!(redirect.path(), "/lightcalendar/oauth/microsoft");
                let port = redirect.port().expect("ephemeral redirect port");
                assert_eq!(
                    redirect_raw,
                    format!("http://localhost:{port}/lightcalendar/oauth/microsoft")
                );
                assert_eq!(params.get("code_challenge_method").unwrap(), "S256");
                let state = params.get("state").unwrap().to_string();
                let req_line = format!(
                    "GET /lightcalendar/oauth/microsoft?error=access_denied&state={state} HTTP/1.1\r\n"
                );
                match std::net::TcpStream::connect(("127.0.0.1", port)) {
                    Ok(mut stream) => {
                        responder = Some(std::thread::spawn(move || {
                            stream
                                .set_read_timeout(Some(Duration::from_secs(5)))
                                .unwrap();
                            write!(stream, "{req_line}Host: localhost:{port}\r\n\r\n").unwrap();
                            let mut response = String::new();
                            stream.read_to_string(&mut response).unwrap();
                            assert!(response.starts_with("HTTP/1.1 400"));
                        }));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                        sandbox_blocked = true;
                        let mut out = Vec::new();
                        let outcome = handle_callback_line(&req_line, &state, &mut out);
                        assert_eq!(
                            outcome,
                            Some(Err("Microsoft sign-in was cancelled".to_string()))
                        );
                        let response = String::from_utf8(out).unwrap();
                        assert!(response.starts_with("HTTP/1.1 400"));
                    }
                    Err(e) => panic!("unexpected loopback connect error: {e}"),
                }
            },
        );
        if sandbox_blocked {
            assert_eq!(
                result.unwrap_err(),
                "Microsoft sign-in timed out; try connecting again"
            );
        } else {
            assert_eq!(result.unwrap_err(), "Microsoft sign-in was cancelled");
            responder.unwrap().join().unwrap();
        }
    }

    #[test]
    fn callback_requires_matching_state_and_one_code() {
        assert_eq!(
            callback_code(
                "GET /lightcalendar/oauth/microsoft?code=abc&state=nonce HTTP/1.1",
                "nonce"
            )
            .unwrap(),
            Some("abc".into())
        );
        assert!(callback_code(
            "GET /lightcalendar/oauth/microsoft?code=abc&state=wrong HTTP/1.1",
            "nonce"
        )
        .is_err());
        assert!(callback_code(
            "GET /lightcalendar/oauth/microsoft?code=a&code=b&state=nonce HTTP/1.1",
            "nonce"
        )
        .is_err());
        assert!(callback_code(
            "GET /lightcalendar/oauth/microsoft?error=access_denied&state=nonce HTTP/1.1",
            "nonce"
        )
        .is_err());
        assert!(callback_code(
            "GET /lightcalendar/oauth/microsoft?code=abc&state=nonce&access_token=unexpected HTTP/1.1",
            "nonce"
        )
        .is_err());
    }

    #[test]
    fn callback_rejects_root_wrong_path_and_path_aliases_even_with_valid_state() {
        for path in [
            "/",
            "/wrong",
            "/lightcalendar/oauth/microsoft/",
            "/lightcalendar/oauth/other/../microsoft",
            "/lightcalendar/oauth/%6dicrosoft",
            "/oauth/microsoft/callback",
            "/lighcalendar/oauth/microsoft",
        ] {
            assert_eq!(
                callback_code(
                    &format!("GET {path}?code=abc&state=nonce HTTP/1.1"),
                    "nonce"
                )
                .unwrap(),
                None
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_callback_socket_refuses_competing_reuse_bind() {
        let listener = callback_listener(0).unwrap();
        let address = listener.local_addr().unwrap();
        assert!(address.ip().is_loopback());
        let competing = socket2::Socket::new(
            socket2::Domain::IPV4,
            socket2::Type::STREAM,
            Some(socket2::Protocol::TCP),
        )
        .unwrap();
        competing.set_reuse_address(true).unwrap();
        assert!(competing.bind(&address.into()).is_err());
    }
    #[test]
    fn graph_all_day_end_is_exclusive_and_cancelled_days_are_not_invented() {
        let raw = serde_json::json!({"id":"a","subject":"trip","isAllDay":true,"start":{"dateTime":"2026-10-30T00:00:00","timeZone":"UTC"},"end":{"dateTime":"2026-11-02T00:00:00","timeZone":"UTC"}});
        let event = parse_event(&raw, "graph:a", "#123456").unwrap();
        assert_eq!(event.start_date, LocalDate::new(2026, 10, 30).unwrap());
        assert_eq!(
            event.end_date_exclusive,
            LocalDate::new(2026, 11, 2).unwrap()
        );
        let shifted = serde_json::json!({"id":"b","isAllDay":true,"originalStartTimeZone":"Europe/Belgrade","originalEndTimeZone":"Europe/Belgrade","start":{"dateTime":"2026-10-29T23:00:00","timeZone":"UTC"},"end":{"dateTime":"2026-10-30T23:00:00","timeZone":"UTC"}});
        let event = parse_event(&shifted, "graph:a", "#123456").unwrap();
        assert_eq!(event.start_date, LocalDate::new(2026, 10, 30).unwrap());
        assert_eq!(
            event.end_date_exclusive,
            LocalDate::new(2026, 10, 31).unwrap()
        );
    }

    #[test]
    fn graph_event_keeps_location_and_outlook_web_link() {
        let raw = serde_json::json!({
            "id": "evt",
            "subject": "Design review",
            "isAllDay": false,
            "location": {"displayName": "Room 4 and video call"},
            "webLink": "https://outlook.office365.com/owa/?itemid=AAMkAGI2T&exvsurl=1&path=/calendar/item",
            "start": {"dateTime": "2026-11-13T15:00:00.0000000", "timeZone": "UTC"},
            "end": {"dateTime": "2026-11-13T16:00:00.0000000", "timeZone": "UTC"}
        });
        let event = parse_event(&raw, "graph:a", "#123456").unwrap();
        let (start, end) = event.timed_span().unwrap();
        assert_eq!(end - start, 60);
        assert_eq!(event.location.as_deref(), Some("Room 4 and video call"));
        assert!(event
            .web_link
            .unwrap()
            .starts_with("https://outlook.office365.com/owa/"));
        let mut hostile = raw.clone();
        hostile["webLink"] = serde_json::json!("https://outlook.office365.com.evil.example/owa/");
        hostile["location"] = serde_json::json!({"displayName": "   "});
        let event = parse_event(&hostile, "graph:a", "#123456").unwrap();
        assert_eq!(event.web_link, None);
        assert_eq!(event.location, None);
    }

    fn empty_snapshot() -> ProviderSnapshot {
        ProviderSnapshot {
            status: ProviderStatus::Available,
            sources: Vec::new(),
            occurrences: Vec::new(),
        }
    }
    #[test]
    fn unparsable_event_is_skipped_and_sibling_events_survive() {
        let events = vec![
            serde_json::json!({"id":"bad","isAllDay":true,"start":{"dateTime":"nonsense","timeZone":"UTC"},"end":{"dateTime":"2026-11-02T00:00:00","timeZone":"UTC"}}),
            serde_json::json!({"id":"ok","isAllDay":true,"start":{"dateTime":"2026-10-30T00:00:00","timeZone":"UTC"},"end":{"dateTime":"2026-10-31T00:00:00","timeZone":"UTC"}}),
        ];
        let (occurrences, skipped) = collect_events(events, "graph:a", "#008573");
        assert_eq!(occurrences.len(), 1);
        assert_eq!(skipped, 1);
    }
    #[test]
    fn failing_calendar_is_recorded_and_other_calendars_still_load() {
        let mut result = empty_snapshot();
        let mut errors = Vec::new();
        let ok = vec![
            serde_json::json!({"id":"ok","isAllDay":true,"start":{"dateTime":"2026-10-30T00:00:00","timeZone":"UTC"},"end":{"dateTime":"2026-10-31T00:00:00","timeZone":"UTC"}}),
        ];
        merge_calendar(
            &mut result,
            &mut errors,
            Err("HTTP 500".into()),
            "Work",
            "graph:a",
            "#008573",
            false,
        )
        .unwrap();
        merge_calendar(
            &mut result,
            &mut errors,
            Ok(ok),
            "Home",
            "graph:b",
            "#008573",
            false,
        )
        .unwrap();
        assert_eq!(result.occurrences.len(), 1);
        assert_eq!(errors, vec!["Work: HTTP 500".to_string()]);
    }
    #[test]
    fn sign_in_failure_stays_a_hard_error() {
        let mut result = empty_snapshot();
        let mut errors = Vec::new();
        let outcome = merge_calendar(
            &mut result,
            &mut errors,
            Err("HTTP 401".into()),
            "Work",
            "graph:a",
            "#008573",
            true,
        );
        assert_eq!(outcome, Err("HTTP 401".to_string()));
        assert!(errors.is_empty());
    }
}
