//! Google Calendar delegated read-only API and desktop PKCE sign-in.
use super::account::{AccountIdentity, AuthTokens, IdentityError};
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

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const SCOPES: &str = "https://www.googleapis.com/auth/calendar.calendarlist.readonly https://www.googleapis.com/auth/calendar.events.readonly";

pub fn valid_client_secret(raw: &str) -> bool {
    let raw = raw.trim();
    (10..256).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\'')
}

pub fn valid_client_id(raw: &str) -> bool {
    let Some(left) = raw.strip_suffix(".apps.googleusercontent.com") else {
        return false;
    };
    left.contains('-')
        && left.len() > 8
        && left
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn callback_listener() -> Result<TcpListener, String> {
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
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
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

pub fn connect(
    client_id: &str,
    client_secret: &str,
    open_browser: impl FnOnce(String),
) -> Result<AuthTokens, String> {
    if !valid_client_id(client_id) {
        return Err("Configure a Google Desktop OAuth client ID first".into());
    }
    if !valid_client_secret(client_secret) {
        return Err("Set the Google Desktop client secret. Google requires it when exchanging the authorization code.".into());
    }
    let listener = callback_listener()?;
    let port = listener
        .local_addr()
        .map_err(|_| "Could not configure sign-in port")?
        .port();
    let redirect = format!("http://127.0.0.1:{port}");
    let verifier = random_key()?;
    let state = random_key()?;
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(Sha256::digest(verifier.as_bytes()));
    let mut auth = url::Url::parse(AUTH_URL).unwrap();
    auth.query_pairs_mut().extend_pairs([
        ("client_id", client_id),
        ("redirect_uri", redirect.as_str()),
        ("response_type", "code"),
        ("scope", SCOPES),
        ("state", state.as_str()),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("access_type", "offline"),
        ("prompt", "select_account consent"),
    ]);
    open_browser(auth.into());
    let deadline = Instant::now() + Duration::from_secs(180);
    let code = loop {
        if Instant::now() >= deadline {
            return Err("Google sign-in timed out; try connecting again".into());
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
                let result = callback_code(&line, &state);
                let success = result.as_ref().is_ok_and(|code| code.is_some());
                let body = if success {
                    "Authorization response received. Return to Lightcal to see the connection result."
                } else {
                    "Sign-in callback rejected. Return to Lightcal or finish sign-in in the original browser tab."
                };
                let response = format!(
                    "HTTP/1.1 {}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    if success { "200 OK" } else { "400 Bad Request" },
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                super::close_callback_stream(&mut stream);
                match result {
                    Ok(Some(code)) => break code,
                    Err(error) if error == "Google sign-in was cancelled" => return Err(error),
                    _ => {}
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
            ("client_secret", client_secret),
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &redirect),
            ("code_verifier", &verifier),
        ],
    )?;
    let refresh_token = response["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
        .ok_or_else(|| {
            "Google did not grant offline calendar access; reconnect and consent".to_string()
        })?;
    let access_token = response["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
        .ok_or_else(|| "Google returned no calendar access token".to_string())?;
    Ok(AuthTokens {
        access_token,
        refresh_token,
    })
}

/// Extracts account identity from Google `calendarList` items.
pub fn extract_identity(calendars: &[Value]) -> Result<AccountIdentity, IdentityError> {
    let primary = calendars
        .iter()
        .find(|calendar| calendar["primary"].as_bool() == Some(true))
        .and_then(|calendar| calendar["id"].as_str())
        .filter(|id| !id.is_empty())
        .ok_or(IdentityError::NoCalendarToRead)?;
    Ok(AccountIdentity {
        account_id: primary.to_string(),
        label: primary.contains('@').then(|| primary.to_string()),
    })
}

/// Reads the signed-in Google account's primary calendar ID without any extra OAuth scope.
pub fn fetch_identity(access_token: &str) -> Result<AccountIdentity, IdentityError> {
    let calendars = pages(
        "https://www.googleapis.com/calendar/v3/users/me/calendarList?maxResults=100",
        access_token,
    )
    .map_err(IdentityError::CalendarRequestFailed)?;
    extract_identity(&calendars)
}

fn callback_code(line: &str, expected_state: &str) -> Result<Option<String>, String> {
    let mut parts = line.split_whitespace();
    if parts.next() != Some("GET") {
        return Ok(None);
    }
    let target = parts.next().ok_or("Invalid sign-in callback")?;
    let path = target.split('?').next().unwrap_or("");
    if path != "/" && !path.is_empty() {
        return Ok(None);
    }
    let callback = url::Url::parse(&format!("http://127.0.0.1{target}"))
        .map_err(|_| "Invalid sign-in callback")?;
    if callback.fragment().is_some() {
        return Ok(None);
    }
    let params: Vec<_> = callback.query_pairs().collect();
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
        return Err("Google sign-in was cancelled".into());
    }
    let codes: Vec<_> = params.iter().filter(|(key, _)| key == "code").collect();
    if codes.len() != 1 || codes[0].1.is_empty() {
        return Err("Google returned no authorization code".into());
    }
    Ok(Some(codes[0].1.to_string()))
}

pub struct GoogleQuery {
    pub snapshot: ProviderSnapshot,
    pub needs_signin: bool,
    pub label: Option<String>,
    pub discovered_identity: Option<AccountIdentity>,
    pub skipped: usize,
}

pub fn query(
    anchor: LocalDate,
    client_id: &str,
    client_secret: &str,
    selected: &BTreeSet<String>,
    account: &StoredAccount,
    store: &SecureStore,
) -> Result<GoogleQuery, String> {
    let client_id = account.client_id.as_deref().unwrap_or(client_id);
    let client_secret = account.client_secret.as_deref().unwrap_or(client_secret);
    if !valid_client_id(client_id) {
        return Err("Set the Google Desktop client ID before refreshing".into());
    }
    if !valid_client_secret(client_secret) {
        return Err("Set the Google Desktop client secret before refreshing".into());
    }
    let refresh = account.refresh_token.as_str();
    let response = crate::net::post_form_detailed(
        TOKEN_URL,
        &[
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh),
        ],
    )
    .map_err(|error| error.message())?;
    let token = response["access_token"]
        .as_str()
        .ok_or("Google returned no calendar access token")?;
    if let Some(rotated) = response["refresh_token"].as_str() {
        // Lock only for this local write; skipped if the account was disconnected meanwhile.
        crate::secure_store::save_rotated_token(
            store,
            RefreshProvider::Google,
            &account.key,
            refresh,
            rotated,
        )
        .map_err(String::from)?;
    }
    let calendars = pages(
        "https://www.googleapis.com/calendar/v3/users/me/calendarList?maxResults=100",
        token,
    )?;
    let discovered_identity = extract_identity(&calendars).ok();
    let label = discovered_identity
        .as_ref()
        .and_then(|id| id.label.clone())
        .or_else(|| account.label.clone());
    let account_label = label
        .clone()
        .unwrap_or_else(|| "Google Calendar".to_string());
    let (from, to) = range(anchor);
    let mut skipped = 0;
    let mut errors: Vec<String> = Vec::new();
    let mut snapshot = ProviderSnapshot {
        status: ProviderStatus::Available,
        sources: Vec::new(),
        occurrences: Vec::new(),
    };
    for calendar in calendars {
        let remote_id = calendar["id"]
            .as_str()
            .ok_or("Google returned a calendar without an ID")?;
        let id = format!("google:{}:{remote_id}", account.key);
        let color = calendar["backgroundColor"]
            .as_str()
            .filter(|s| {
                s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
            })
            .unwrap_or("#008573");
        snapshot.sources.push(CalendarSource {
            id: id.clone(),
            name: calendar["summary"].as_str().unwrap_or("Google").into(),
            account_label: account_label.clone(),
            color_hex: color.into(),
        });
        if !selected.contains(&id) {
            continue;
        }
        let mut uri = url::Url::parse("https://www.googleapis.com/calendar/v3/calendars/").unwrap();
        uri.path_segments_mut()
            .map_err(|_| "Invalid Google path")?
            .pop_if_empty()
            .push(remote_id)
            .push("events");
        uri.query_pairs_mut()
            .append_pair("singleEvents", "true")
            .append_pair("orderBy", "startTime")
            .append_pair("maxResults", "250")
            .append_pair(
                "timeMin",
                &format!(
                    "{:04}-{:02}-{:02}T00:00:00Z",
                    from.year, from.month, from.day
                ),
            )
            .append_pair(
                "timeMax",
                &format!("{:04}-{:02}-{:02}T00:00:00Z", to.year, to.month, to.day),
            );
        let name = calendar["summary"].as_str().unwrap_or("Google");
        skipped += merge_calendar(
            &mut snapshot,
            &mut errors,
            pages(uri.as_str(), token),
            name,
            &id,
            color,
        )?;
    }
    if !errors.is_empty() {
        snapshot.status = ProviderStatus::ProviderUnavailable(errors.join("\n"));
    }
    Ok(GoogleQuery {
        snapshot,
        needs_signin: false,
        label,
        discovered_identity,
        skipped,
    })
}

fn with_page_token(current: &str, token: &str) -> String {
    let mut continued = url::Url::parse(current).unwrap();
    let pairs: Vec<(String, String)> = continued
        .query_pairs()
        .filter(|(key, _)| key != "pageToken")
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    continued
        .query_pairs_mut()
        .clear()
        .extend_pairs(pairs)
        .append_pair("pageToken", token);
    continued.to_string()
}

fn collect_events(
    events: Vec<Value>,
    source: &str,
    color: &str,
) -> (Vec<CalendarOccurrence>, usize) {
    let mut occurrences = Vec::new();
    let mut skipped = 0;
    for event in events {
        if event["status"].as_str() == Some("cancelled") {
            continue;
        }
        match parse_event(&event, source, color) {
            Ok(occurrence) => occurrences.push(occurrence),
            Err(_) => skipped += 1,
        }
    }
    (occurrences, skipped)
}

/// Sign-in failure aborts the provider; any other failure is recorded and the rest still load.
fn merge_calendar(
    snapshot: &mut ProviderSnapshot,
    errors: &mut Vec<String>,
    outcome: Result<Vec<Value>, String>,
    name: &str,
    source: &str,
    color: &str,
) -> Result<usize, String> {
    let hard = matches!(&outcome, Err(error) if crate::net::is_sign_in_required(error));
    let outcome = outcome.map(|events| collect_events(events, source, color));
    super::merge_calendar(snapshot, errors, outcome, name, hard)
}

fn pages(raw: &str, token: &str) -> Result<Vec<Value>, String> {
    collect_pages(raw, |current| {
        let url = crate::net::https_url(current)?;
        if url.host_str() != Some("www.googleapis.com") || url.port().is_some() {
            return Err("Rejected an unexpected Google Calendar address".into());
        }
        let (status, bytes) = crate::net::get(current, Some(token), 8 * 1024 * 1024)?;
        if status == 401 {
            return Err(crate::net::SIGN_IN_REQUIRED_MESSAGE.into());
        }
        if status != 200 {
            return Err(format!("Google calendar request failed (HTTP {status})"));
        }
        serde_json::from_slice(&bytes).map_err(|_| "Invalid Google calendar response".into())
    })
}

fn collect_pages(
    raw: &str,
    mut fetch: impl FnMut(&str) -> Result<Value, String>,
) -> Result<Vec<Value>, String> {
    let mut next = Some(raw.to_string());
    let mut items = Vec::new();
    for _ in 0..20 {
        let Some(current) = next.take() else {
            return Ok(items);
        };
        let page = fetch(&current)?;
        let list = page["items"].as_array().cloned().unwrap_or_default();
        items.extend(list);
        if items.len() > 20_000 {
            return Err("Google calendar response exceeded the supported event limit".into());
        }
        next = page["nextPageToken"]
            .as_str()
            .map(|token| with_page_token(&current, token));
        if next.is_none() {
            return Ok(items);
        }
    }
    Err("Google calendar pagination exceeded the supported limit".into())
}

fn parse_event(event: &Value, source: &str, color: &str) -> Result<CalendarOccurrence, String> {
    let all_day = event["start"]["date"].is_string();
    if all_day != event["end"]["date"].is_string() {
        return Err("Google event start and end have different value types".into());
    }
    let start = google_bound(&event["start"], true)?;
    let end = google_bound(&event["end"], false)?;
    if (all_day && end.0 < start.0) || (!all_day && end.2 < start.2) {
        return Err("Google event ends before its start".into());
    }
    let date = |dt: chrono::NaiveDate| {
        LocalDate::new(dt.year(), dt.month() as u8, dt.day() as u8)
            .ok_or_else(|| "Event date is outside supported range".to_string())
    };
    let start_date = date(start.0)?;
    let mut end_date = date(end.0)?;
    if all_day {
        // Google all-day end.date is already exclusive.
    } else if end.1 == chrono::NaiveTime::MIN && end_date > start_date {
    } else {
        end_date = end_date.add_days(1);
    }
    let end_exclusive = end_date.max(start_date.add_days(1));
    Ok(CalendarOccurrence {
        source_id: source.into(),
        event_id: event["id"].as_str().unwrap_or("").into(),
        color_hex: color.into(),
        start_date,
        end_date_exclusive: end_exclusive,
        is_all_day: all_day,
        title: event["summary"].as_str().unwrap_or("").into(),
        time_label: if all_day {
            String::new()
        } else {
            format!("{:02}:{:02}", start.1.hour(), start.1.minute())
        },
        start_minutes: (!all_day)
            .then(|| super::wall_minutes(start.0.and_time(start.1)))
            .flatten(),
        end_minutes: (!all_day)
            .then(|| super::wall_minutes(end.0.and_time(end.1)))
            .flatten(),
        location: super::optional_text(event["location"].as_str()),
        web_link: super::event_link(event["htmlLink"].as_str()),
        note: None,
    })
}

fn google_bound(
    value: &Value,
    start: bool,
) -> Result<(chrono::NaiveDate, chrono::NaiveTime, i64), String> {
    if let Some(day) = value["date"].as_str() {
        let date = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .map_err(|_| "Google event has an invalid date")?;
        return Ok((date, chrono::NaiveTime::MIN, 0));
    }
    let raw = value["dateTime"].as_str().ok_or(if start {
        "Google event has no start"
    } else {
        "Google event has no end"
    })?;
    let parsed = chrono::DateTime::parse_from_rfc3339(raw)
        .map_err(|_| "Google event has an invalid date/time")?;
    let instant = parsed.with_timezone(&chrono::Local);
    Ok((instant.date_naive(), instant.time(), parsed.timestamp()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_desktop_client_ids_only() {
        assert!(valid_client_id(
            "1234567890-abc_DEF.apps.googleusercontent.com"
        ));
        assert!(!valid_client_id("not-a-google-id"));
        assert!(!valid_client_id("secret"));
        assert!(valid_client_secret("GOCSPX-abcdefghij123456"));
        assert!(!valid_client_secret(""));
        assert!(!valid_client_secret("short"));
    }

    #[test]
    fn callback_accepts_loopback_root_and_rejects_a_mismatch() {
        assert_eq!(
            callback_code("GET /?code=abc&state=nonce HTTP/1.1", "nonce").unwrap(),
            Some("abc".into())
        );
        let google = "GET /?state=nonce&iss=https://accounts.google.com&code=4/0fake-code_with-slash&scope=https://www.googleapis.com/auth/calendar.events.readonly HTTP/1.1";
        assert_eq!(
            callback_code(google, "nonce").unwrap(),
            Some("4/0fake-code_with-slash".into())
        );
        assert!(callback_code("GET /?error=access_denied&state=nonce HTTP/1.1", "nonce").is_err());
        assert!(callback_code("GET /?code=abc&state=other HTTP/1.1", "nonce").is_err());
    }

    #[test]
    fn page_token_replaces_the_previous_token() {
        let first = with_page_token(
            "https://www.googleapis.com/calendar/v3/users/me/calendarList?maxResults=100",
            "a",
        );
        let second = with_page_token(&first, "b");
        assert_eq!(second.matches("pageToken=").count(), 1);
        assert!(second.contains("pageToken=b"));
        assert!(second.contains("maxResults=100"));
        assert!(!second.contains("pageToken=a"));
    }

    #[test]
    fn pagination_accepts_a_complete_twentieth_page_and_rejects_more() {
        for complete in [true, false] {
            let mut fetched = 0;
            let result = collect_pages("https://www.googleapis.com/calendar/v3/test", |_| {
                fetched += 1;
                let mut page = serde_json::json!({"items": [{"id": fetched}]});
                if fetched < 20 || !complete {
                    page["nextPageToken"] = serde_json::json!(fetched.to_string());
                }
                Ok(page)
            });
            assert_eq!(fetched, 20);
            if complete {
                assert_eq!(result.unwrap().len(), 20);
            } else {
                assert_eq!(
                    result.unwrap_err(),
                    "Google calendar pagination exceeded the supported limit"
                );
            }
        }
    }

    #[test]
    fn one_unreadable_event_does_not_drop_the_rest() {
        let events = vec![
            serde_json::json!({"id":"ok","summary":"Standup","start":{"date":"2026-10-31"},"end":{"date":"2026-11-01"}}),
            serde_json::json!({"id":"bad","summary":"Broken","start":{}}),
            serde_json::json!({"id":"gone","status":"cancelled","start":{"date":"2026-10-31"},"end":{"date":"2026-11-01"}}),
        ];
        let (occurrences, skipped) = collect_events(events, "google:primary", "#008573");
        assert_eq!(skipped, 1);
        assert_eq!(occurrences.len(), 1);
        assert_eq!(occurrences[0].event_id, "ok");
        assert_eq!(
            occurrences[0].start_date,
            LocalDate::new(2026, 10, 31).unwrap()
        );
        assert_eq!(
            occurrences[0].end_date_exclusive,
            LocalDate::new(2026, 11, 1).unwrap()
        );
    }

    #[test]
    fn timed_event_keeps_its_span_location_and_calendar_link() {
        let raw = serde_json::json!({
            "id": "evt",
            "summary": "Coffee with Maya",
            "location": "  Café Lumen,
        Main street ",
            "htmlLink": "https://www.google.com/calendar/event?eid=ZXZ0IGV4YW1wbGU",
            "start": {"dateTime": "2026-11-01T10:00:00Z"},
            "end": {"dateTime": "2026-11-01T11:30:00Z"}
        });
        let event = parse_event(&raw, "google:primary", "#008573").unwrap();
        let (start, end) = event.timed_span().unwrap();
        assert_eq!(end - start, 90);
        assert_eq!(event.location.as_deref(), Some("Café Lumen, Main street"));
        assert_eq!(
            event.web_link.as_deref(),
            Some("https://www.google.com/calendar/event?eid=ZXZ0IGV4YW1wbGU")
        );
        let hostile = serde_json::json!({
            "id": "x",
            "htmlLink": "https://evil.example/calendar/event?eid=1",
            "start": {"date": "2026-11-01"},
            "end": {"date": "2026-11-02"}
        });
        let event = parse_event(&hostile, "google:primary", "#008573").unwrap();
        assert_eq!(event.web_link, None);
        assert_eq!(event.location, None);
        assert_eq!(event.timed_span(), None);

        let inverted_same_day = serde_json::json!({
            "id": "inv",
            "start": {"dateTime": "2026-11-01T11:30:00Z"},
            "end": {"dateTime": "2026-11-01T10:00:00Z"}
        });
        assert!(parse_event(&inverted_same_day, "google:primary", "#008573").is_err());

        let mismatched_bounds = serde_json::json!({
            "id": "mis",
            "start": {"date": "2026-11-01"},
            "end": {"dateTime": "2026-11-01T10:00:00Z"}
        });
        assert!(parse_event(&mismatched_bounds, "google:primary", "#008573").is_err());
    }

    fn empty_snapshot() -> ProviderSnapshot {
        ProviderSnapshot {
            status: ProviderStatus::Available,
            sources: Vec::new(),
            occurrences: Vec::new(),
        }
    }
    #[test]
    fn failing_calendar_including_pagination_limit_is_isolated() {
        let mut snapshot = empty_snapshot();
        let mut errors = Vec::new();
        let ok = vec![
            serde_json::json!({"id":"ok","summary":"A","start":{"date":"2026-10-31"},"end":{"date":"2026-11-01"}}),
            serde_json::json!({"id":"bad","start":{}}),
        ];
        let first = merge_calendar(
            &mut snapshot,
            &mut errors,
            Err("Google calendar pagination exceeded the supported limit".into()),
            "Work",
            "google:a",
            "#008573",
        );
        let second = merge_calendar(
            &mut snapshot,
            &mut errors,
            Ok(ok),
            "Home",
            "google:b",
            "#008573",
        );
        assert_eq!(first, Ok(0));
        assert_eq!(second, Ok(1));
        assert_eq!(snapshot.occurrences.len(), 1);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].starts_with("Work: "));
    }
    #[test]
    fn sign_in_required_is_still_a_hard_error() {
        let mut snapshot = empty_snapshot();
        let mut errors = Vec::new();
        let outcome = merge_calendar(
            &mut snapshot,
            &mut errors,
            Err("Sign-in expired or consent was revoked; sign in again".into()),
            "Work",
            "google:a",
            "#008573",
        );
        assert!(outcome.unwrap_err().contains("sign in again"));
        assert!(errors.is_empty());
    }
}
