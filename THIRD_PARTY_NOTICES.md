# Third-Party Notices

Lightcal is distributed under the GNU General Public License v3.0 only (`GPL-3.0-only`). See [LICENSE](LICENSE) for the full license text.

This distribution incorporates the following open-source Rust crates:

| Crate | Version | License (SPDX) | Upstream Repository |
| --- | --- | --- | --- |
| `slint` / `slint-build` | `1.18.1` | `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0` | https://github.com/slint-ui/slint |
| `chrono` | `0.4.45` | `MIT OR Apache-2.0` | https://github.com/chronotope/chrono |
| `serde` | `1.0.229` | `MIT OR Apache-2.0` | https://github.com/serde-rs/serde |
| `serde_json` | `1.0.154` | `MIT OR Apache-2.0` | https://github.com/serde-rs/json |
| `tray-icon` | `0.26.1` | `MIT OR Apache-2.0` | https://github.com/tauri-apps/tray-icon |
| `muda` | `0.21.2` | `Apache-2.0 OR MIT` | https://github.com/tauri-apps/muda |
| `windows` | `0.61.3` | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| `windows-sys` | `0.61.2` | `MIT OR Apache-2.0` | https://github.com/microsoft/windows-rs |
| `skrifa` | `0.49.0`; `0.44.0` (through Slint) | `MIT OR Apache-2.0` | https://github.com/googlefonts/fontations |
| `zeno` | `0.3.3` | `Apache-2.0 OR MIT` | https://github.com/dfrg/zeno |
| `winres` | `0.1.12` | `MIT` | https://github.com/mxre/winres |
| `ical` | `0.11.0` | `Apache-2.0` (upstream LICENSE file) | https://github.com/Peltoche/ical-rs |
| `rrule` | `0.14.0` | `MIT OR Apache-2.0` | https://github.com/fmeringdal/rust-rrule |
| `chrono-tz` | `0.10.4` | `MIT OR Apache-2.0` | https://github.com/chronotope/chrono-tz |
| `ureq` | `3.5.0` | `MIT OR Apache-2.0` | https://github.com/algesten/ureq |
| `native-tls` | `0.2.18` | `MIT OR Apache-2.0` | https://github.com/rust-native-tls/rust-native-tls |
| `sha2` | `0.11.1` | `MIT OR Apache-2.0` | https://github.com/RustCrypto/hashes |
| `socket2` | `0.6.5` | `MIT OR Apache-2.0` | https://github.com/rust-lang/socket2 |
| `base64` | `0.23.1` | `MIT OR Apache-2.0` | https://github.com/marshallpierce/rust-base64 |
| `getrandom` | `0.4.3` | `MIT OR Apache-2.0` | https://github.com/rust-random/getrandom |
| `url` | `2.5.8` | `MIT OR Apache-2.0` | https://github.com/servo/rust-url |

## Design & Typography References

- **NSIS installer runtime**: the Windows setup and uninstaller use NSIS (zlib/libpng license), Modern UI, and the public-domain LZMA compressor. The full compiler-distribution notice is installed as `NSIS-LICENSE.txt`; see https://nsis.sourceforge.io/License. NSIS is a packaging tool, not a Cargo dependency.
- **IBM Plex Sans** (v1.1.0, Regular / Medium / SemiBold / Bold): bundled under the SIL Open Font License 1.1 (`crates/lightcal/assets/fonts/ibm-plex-sans/LICENSE.txt`, distributed alongside Lightcal as `IBM-Plex-Sans-LICENSE.txt`; https://github.com/IBM/plex) for all Latin and Cyrillic UI locales. East Asian locales (`ja`, `ko`, `zh-Hans`) fall back to OS system CJK faces (`Microsoft YaHei UI` on Windows when installed; `Hiragino Sans`, `Apple SD Gothic Neo`, `PingFang SC` on macOS). The Windows tray date icon continues to read Segoe UI Variable (or Segoe UI Bold) from `%WINDIR%\Fonts` at runtime. Earlier design mockups used **Onest** (SIL OFL 1.1); see `design/fonts/`.
- **Radix Colors**: the Gray + Teal palette is adapted from Radix Colors (MIT; Copyright 2021-2022 Modulz and 2022-Present WorkOS). Source: https://github.com/radix-ui/colors. License: `design/palettes/RADIX-LICENSE.txt`. This does not add a web or JavaScript runtime dependency.


## macOS release framework

macOS release bundles include [Sparkle 2](https://github.com/sparkle-project/Sparkle), distributed under the MIT license with additional third-party component notices. The pinned distribution's complete LICENSE is copied into `Contents/Resources/Sparkle-LICENSE` in every release bundle. Sparkle is not included in unsigned review bundles. Apple system frameworks are linked from macOS and are not redistributed.
