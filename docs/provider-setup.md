# Outlook, ICS, and update setup

## Local build configuration

Copy `.env.example` in the repository root to `.env`. Git ignores `.env`. Public client IDs and the Google Desktop client secret belong there:

```dotenv
LIGHTCAL_MICROSOFT_CLIENT_ID=
LIGHTCAL_GOOGLE_CLIENT_ID=
LIGHTCAL_GOOGLE_CLIENT_SECRET=
LIGHTCAL_UPDATE_CERT_SHA256=
```

Cargo's build script reads those keys from the process environment, then from `.env`, including explicitly empty values. Values may be unquoted or enclosed in single or double quotes. Shell expansion, multiline values, and inline comments are not supported. Rebuild after changing a value. The release script loads the same `.env` file.

`just github-env` copies the same keys to GitHub Actions for tag builds: the two client IDs and `LIGHTCAL_UPDATE_CERT_SHA256` become repository variables, and `LIGHTCAL_GOOGLE_CLIENT_SECRET` becomes an encrypted repository secret passed to `gh` on stdin. Like the build script, it reads the process environment, where an explicitly empty value wins, then `.env` only; it runs Bun with `--no-env-file` so `.env.local` and similar files are ignored. It checks each value with the app's own rules first, skips empty keys so they do not clear GitHub, and never prints values. On Windows it also requires `LIGHTCAL_UPDATE_CERT_SHA256` to include the SHA-256 of the `SIGN_CERT_SHA1` certificate, so SimplySign Desktop must be signed in; `--skip-pin-check` syncs without that comparison. Elsewhere it notes that the pin was not compared. `just github-env --dry-run` previews the changes.

The public Microsoft Client ID is build configuration only (`LIGHTCAL_MICROSOFT_CLIENT_ID` in `.env`); Settings never displays or edits it. Obsolete per-user Client ID preferences are ignored. A failed/cancelled connection preserves the previous account credentials. Existing OAuth credentials retain their own client association, so changing a build default does not refresh an old token using a different registration.

Do not put refresh/access tokens, account passwords, or private ICS URLs in environment files. The app needs no Microsoft client secret. Google’s Desktop client still requires `LIGHTCAL_GOOGLE_CLIENT_SECRET` on the token exchange; keep that value only in the ignored `.env` file and the GitHub repository secret, never in Git. Windows protects refresh tokens and feed URLs using current-user DPAPI in the application data directory (`credentials.dpapi`). They cannot be carried to another user/computer as ordinary settings. `LIGHTCAL_DATA_DIR` redirects app-owned data during development.

## Register Microsoft Graph access

The account used for Edge or Microsoft Store publishing is not automatically an Entra app registration. Prefer the business account if it has access to an Entra workforce directory and permission to register applications. No paid service purchase is part of this setup; if the portal reports a tenant/permission restriction, inspect that specific restriction before proceeding.

1. Sign in at [Microsoft Entra admin center](https://entra.microsoft.com/). Select the intended directory if the account belongs to several.
2. Open **Entra ID → App registrations → New registration**. Use a recognizable name, for example `Lightcal Desktop`.
3. Choose **Any Entra ID tenant + personal Microsoft accounts**, or the equivalent label **Accounts in any organizational directory and personal Microsoft accounts**. This matches the app's `common` authority and permits Outlook.com as well as work/school accounts, subject to their administrator policies.
4. Register the application and copy **Application (client) ID** from Overview. This is a public GUID, not a secret.
5. Under **Authentication → Add a platform**, choose **Mobile and desktop applications**. Register the system-browser redirect URI **`http://localhost/lightcalendar/oauth/microsoft`**. Use the native/public desktop platform, not Web or SPA. The desktop platform ignores the port, so the app binds a free loopback port and sends `http://localhost:{port}/lightcalendar/oauth/microsoft`. It does not listen on port 80. The path must match the registered URI. `lightcalendar` includes the `t`; the earlier `lighcalendar` spelling was a typo. Remove the old root-only redirect if it is no longer needed. Windows socket exclusivity is set before binding to prevent a competing reuse bind; the exact callback path, per-attempt state, and PKCE S256 are all required. The path is routing, not a secret or a replacement for PKCE.
6. Under **API permissions → Add a permission → Microsoft Graph → Delegated permissions**, add **`Calendars.Read`**. Do not add `Calendars.ReadWrite`, application-level calendar permissions, mail access, or a client secret. The app also requests `offline_access` during user consent so it can refresh its read-only access. Remove the default `User.Read` permission if it is not needed by another use of the registration.
7. If the tenant requires admin consent, have its administrator approve the delegated permission under the organization's policy. Otherwise the user consents in the normal browser flow. Do not turn on implicit token grants or password/device-code flows for this app.
8. Set `LIGHTCAL_MICROSOFT_CLIENT_ID` in build configuration and rebuild. Click **Connect Outlook**, choose the account in the browser, and inspect/accept the requested read-only calendar permission yourself.
9. Return to Lightcal, verify the **Outlook connected** status and account label, and check the calendars to display. The first connection selects none. Events come from Graph's `calendarView`, including server-expanded recurring instances and exceptions, with pagination. Only selected calendars' events are requested.

If sign-in fails, retain the error code shown by Microsoft; never share the callback URL, authorization code, or token. `AADSTS50011` usually indicates a redirect/platform mismatch. An organizational account may lack an Exchange Online mailbox or be restricted by policy even though sign-in works. Lightcal supports up to five Microsoft and five Google accounts at once ([ADR 0018](decisions/0018-multiple-accounts.md)), stored in `accounts.dpapi` on Windows (migrated non-destructively from `credentials.dpapi`) and the `"accounts-v2"` Keychain slot on macOS (migrated from `"default"`). Disconnect removes local tokens for that account only and does not delete remote calendars or revoke the entire provider account.

## Register Google Calendar access

Google sign-in is a separate desktop OAuth client. It does not replace Microsoft Graph.

1. In Google Cloud, create an OAuth client of type **Desktop**. Copy the client ID (`….apps.googleusercontent.com`) and the client secret shown for that client.
2. The app sends `http://127.0.0.1:{port}` with a free port. Google’s desktop loopback accepts that port without registering each one. Scopes are `calendar.calendarlist.readonly` and `calendar.events.readonly` only.
3. Set `LIGHTCAL_GOOGLE_CLIENT_ID` in `.env` and rebuild so the client id is embedded. Set `LIGHTCAL_GOOGLE_CLIENT_SECRET` in the same ignored `.env` file and rebuild. The build script embeds it without printing it: Google documents that a Desktop client secret cannot stay confidential in a distributed app, and security rests on PKCE and the loopback redirect. A value in the process environment or a `.env` beside the working directory or executable overrides the embedded one at startup; restart after changing it. The app stores the secret in use with the refresh token. Google requires the secret when exchanging the code, even with PKCE. In Accounts, choose **Add an account**, then **Google Calendar**. The system browser asks for read-only calendar access. The first connection selects no calendars.
4. Disconnect removes the local refresh token. It does not delete remote events or revoke the Google account itself.

Windows CI reads the public client ID from the repository variable `LIGHTCAL_GOOGLE_CLIENT_ID` and the client secret from the repository secret `LIGHTCAL_GOOGLE_CLIENT_SECRET`, so tag builds can sign in to Google once both are set. Pull requests from forks receive no secrets and build without Google sign-in. Do not copy a developer `.env` into a release archive or installer. Transport/configuration errors keep the saved Google account available for manual Refresh; expired authorization instead offers Reconnect.

For an existing account, Reconnect reuses the client ID and secret from its protected credential record after restart, including when the original `.env` is no longer present. Those values stay in memory and the protected store; they are not written to preference JSON. Disconnect removes the protected account record, so a later fresh connection again needs configured client values.

This implementation does not use CalDAV, Windows account settings, or a web container as a substitute for Graph or Google Calendar.

## Add a private ICS subscription

In Accounts, choose **Add an account**, then **Private ICS link**. Enter a calendar name and the provider's direct HTTPS ICS address, then choose **Subscribe**. The app validates the download and parses it before saving the protected subscription; check the resulting source to display its events. The URL is cleared from the input after successful connection. Remove deletes the local subscription and its selection.

Use a direct UTF-8 `VCALENDAR` response with HTTP 200. Embedded username/password credentials, plain HTTP, fragments, redirects, and non-calendar responses are rejected. A private feed URL grants access to that feed: use the provider's revoke/regenerate operation if it is exposed elsewhere.

Supported: folded lines, escaped text, DATE and DATE-TIME values, UTC/floating/IANA timezones, exclusive `DTEND`, `DURATION`, RRULE expansion, RDATE, EXDATE, cancelled instances, and moved `RECURRENCE-ID` overrides. Unsupported custom VTIMEZONE names, EXRULE, RDATE periods, and `RANGE=THISANDFUTURE` overrides report errors. The parser enforces download and recurrence limits instead of silently showing truncated data. Accounts → Add account → Private ICS link shows one address field with a privacy note; Lightcal names the subscription after the address host. Validation progress and errors appear under the field, which allows retry after a failure and prevents duplicate submissions while busy. Existing-feed refresh errors appear as a quiet line in that feed's account card. A successful fixture test does not establish compatibility with every provider's export.

Sources refresh when selected, on month navigation and manually, plus every 15 minutes while the app runs. No push notification subscription or remote event-writing operation is used. Windows AppointmentStore remains an optional, off-by-default legacy switch available in Accounts in both its enabled and disabled states.

## Enable signed update installation with SimplySign

Update checking and installation have separate switches on About, reachable from the footer link **About Lightcal** or from App → Updates → **Details** when an update is found. Daily automatic checking is enabled by default on both platforms and can be turned off in About ([ADR 0019](decisions/0019-macos-support.md#update-check-default-follow-up)); automatic installation stays off by default. Enabling automatic installation also enables startup/daily checking. About shows the update status card, then the GitHub repository, koona.app, license and release-notes links; scroll within About to reach the two automatic-update switches. When a stable update is found, builds with a configured signer offer **Install and restart** (plus a **View release** link); builds without one offer **View release ↗**, which opens the GitHub release page instead of downloading. Installation progress and errors appear in the update card, and installation cannot be submitted twice while busy. Publication is not automatic.

1. Sign in to Certum SimplySign Desktop. Put the code-signing certificate's SHA-1 thumbprint in `SIGN_CERT_SHA1` in `.env`. Build with `just release build`, then sign `target/dist/lightcal.exe` with `just release sign`. That runs `signtool`. Keep signing keys in SimplySign.
2. Run `just release certificate-info`. It first requires a valid Authenticode signature, then prints the public certificate's **SHA-256** fingerprint. A Windows certificate UI may label a SHA-1 value as a thumbprint: that is not the 64-hex-character value required here.
3. Put the SHA-256 value in `LIGHTCAL_UPDATE_CERT_SHA256` in `.env`. It is the certificate's fingerprint, not a file checksum: until November 2, 2026 the pin held the SHA-256 of an old `lightcal.exe`, so builds made with it, including 1.0.1 and 1.0.2, rejected every automatic update. `just github-env` refuses a pin that leaves out the `SIGN_CERT_SHA1` certificate (see above), and `just sign-draft` and `just publish-release` refuse an executable whose pin is not its signer's fingerprint. `LIGHTCAL_UPDATE_CERT_SHA256` also accepts a comma-separated list of fingerprints; list the current and the next certificate to ship a renewal one release early, and a malformed entry disables automatic installation. After a renewal without that overlap, users may need to download the installer manually. Rebuild so the certificate pin is embedded, and sign the final rebuilt executable again. Rebuilding invalidates a previous signature because it produces different bytes.
4. Run `just release verify` and `just release package`, or `just release` when SimplySign is signed in. `signtool` returning is not proof of signing; verification must pass after it returns.
5. When the owner authorizes release publication, tag a newer stable version that is contained in `main`. CI opens an unsigned draft; it does not publish. On the Windows PC where Certum SimplySign Desktop is signed in, run `just sign-draft vX.Y.Z`, then `just publish-release vX.Y.Z`. The updater installs the published asset named exactly `lightcal.exe`, not an installer or ZIP. CI artifacts and the unsigned draft files are review builds and must not be presented as signed releases. A build from a stable `vX.Y.Z` tag reports that version in About and in ProductVersion. Without `LIGHTCAL_UPDATE_CERT_SHA256`, **Install and restart** is replaced by **Download**, which opens the newer GitHub release instead of failing inside the app. See [Sign a release from Windows](windows-installer.md#sign-a-release-from-windows).
6. Validate an update between two disposable, signed portable installations before enabling it for real users. Check wrong signer, modified payload, downgrade, locked/unwritable directory, failed restart, and recovery. Automated tests exercise temporary file replacement/rollback, never the owner's real installed executable.

Installation requires a valid Authenticode chain, exact pinned certificate SHA-256, a signed ProductVersion matching the newer release tag, and a trusted existing installation. It downloads to a bounded staging directory, starts a helper, waits for a readiness handshake and the main process to exit, then replaces the executable on the installation volume and restarts. An immediate restart failure restores the previous file; a previous EXE is retained for manual recovery. Result/error text is recorded beside the staged plan under the app data `updates` directory. This is Windows x64 portable-update support, not an MSIX/Store or elevated Program Files installer. Certificate renewal/rotation needs a reviewed transition release; no key rotation mechanism is implemented yet.

## Sources and validation limits

- [Register an application](https://learn.microsoft.com/en-us/entra/identity-platform/quickstart-register-app)
- [Microsoft desktop authorization code flow and PKCE](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-auth-code-flow)
- [Redirect URI matching](https://learn.microsoft.com/en-us/entra/identity-platform/reply-url)
- [Graph calendarView, recurring instances, and timezone behavior](https://learn.microsoft.com/en-us/graph/api/calendar-list-calendarview?view=graph-rest-1.0)
- [iCalendar RFC 5545](https://www.rfc-editor.org/rfc/rfc5545)

Live delegated sign-in, populated Outlook events, private ICS compatibility, and actual signed upgrade/restart require separately configured and verified credentials/certificates. A syntactically valid Client ID or certificate fingerprint alone does not establish successful authentication or signing trust. No credentials were invented or committed, and no release was pushed/published during implementation.

Local verification on 2026-10-30 used Rust 1.99.1: workspace tests, Clippy with warnings denied, formatting, Markdown checks, headless light/dark settings rendering, and optimized portable EXE/ZIP builds. Tests include recurrence exceptions/DST, callback state validation and loopback cancellation, unsigned-payload rejection, changed-download rejection, and isolated Windows atomic file replacement/rollback. ProductVersion/FileVersion are `0.1.0`; the unsigned optimized payload is approximately 13.46 MiB. That is executable file size, not process memory or idle CPU evidence. No live account, signing identity, or installed executable was modified by those tests.

## macOS direct accounts

The macOS build uses the same public desktop OAuth registrations and read-only
scopes as Windows. Google must use the **Desktop app** client type, which supports
a loopback redirect on macOS; do not substitute an iOS/macOS mobile client.
Microsoft uses the registered localhost callback path documented above.

Configure these values in the ignored root `.env` or build environment, then
rebuild the app:

- `LIGHTCAL_MICROSOFT_CLIENT_ID`
- `LIGHTCAL_GOOGLE_CLIENT_ID`
- `LIGHTCAL_GOOGLE_CLIENT_SECRET`

The Mac tag workflow reads the client IDs from GitHub environment variables and
the Google desktop secret from a protected GitHub secret. Release packaging fails
if this configuration is absent. Keep values out of commits and chat messages.
The development checkout is configured through its ignored local file. Live
account consent and calendar access still require the owner to sign in explicitly.

Launch `target/macos/Lightcal.app` normally, without synthetic calendars or
`LIGHTCAL_DATA_DIR`, then choose Google or Outlook in Settings → Accounts.
The app stores refresh tokens in its own generic-password Keychain item, reads
selected calendars off the UI thread and removes local credentials on disconnect.
EventKit permission is separate and is not required for either direct provider.
Local Lightcal events and private ICS subscriptions remain unavailable on Mac.
Automated tests mock all Keychain operations and use temporary data.

References: [Google desktop OAuth](https://developers.google.com/identity/protocols/oauth2/native-app),
[Microsoft desktop redirects](https://learn.microsoft.com/entra/identity-platform/reply-url),
and [Apple generic-password items](https://developer.apple.com/documentation/security/ksecclassgenericpassword).
