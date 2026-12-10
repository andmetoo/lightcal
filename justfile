set windows-shell := ["pwsh.exe", "-NoLogo", "-NoProfile", "-Command"]

default:
    @just --list

# Quality gate: docs, notices, script tests, format, Clippy, tests (includes native-smoke on macOS)
check: _check-common _check-rust

_check-common:
    bun scripts/check-docs.ts
    bun test scripts
    cargo fmt --all -- --check

[macos]
_check-rust:
    cargo clippy --workspace --all-targets --features native-smoke --locked -- -D warnings
    cargo test --workspace --features native-smoke --locked

[linux]
[windows]
_check-rust:
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo test --workspace --locked

# Render headless UI snapshots at 2x scale; optional substring filter
[positional-arguments]
[script("bun", "--no-env-file")]
[extension(".ts")]
snapshots dir="target/snapshots" filter="":
    const [dir, filter] = process.argv.slice(2);
    const targetDir = dir || "target/snapshots";
    const args = ["run", "-p", "lightcal", "--locked", "--", "--render-snapshots", targetDir, "--scale", "2"];
    if (filter) args.push(`--filter=${filter}`);
    const { exitCode } = Bun.spawnSync(["cargo", ...args], { stdio: ["inherit", "inherit", "inherit"] });
    process.exit(exitCode ?? 1);

# Nonvisual macOS AppKit/Slint lifecycle smoke check
[macos]
smoke-macos:
    cargo build -p lightcal --locked --features native-smoke
    bun scripts/smoke-macos.ts

# Recipes with pass-through arguments run as Bun scripts, so each argument
# reaches the command unchanged (no shell splitting or evaluation).

# Compact calendar; extra flags pass through to lightcal
[positional-arguments]
[script("bun")]
[extension(".ts")]
run *args:
    const { exitCode } = Bun.spawnSync(["cargo", "run", "-p", "lightcal", "--", "--compact", ...process.argv.slice(2)], { stdio: ["inherit", "inherit", "inherit"] });
    process.exit(exitCode ?? 1);

# Sample events only; never connects to real calendars
run-demo: (run "--synthetic-calendars")

# Read-only Windows calendar probe, excluded from ordinary tests
probe-calendars:
    cargo test -p lightcal real_windows_store_does_not_crash -- --ignored --nocapture

# Release step: build | sign | verify | certificate-info | package | sign-installer | release
[positional-arguments]
[script("bun")]
[extension(".ts")]
release step="release" *args:
    const { exitCode } = Bun.spawnSync(["bun", "run", "scripts/release.ts", ...process.argv.slice(2)], { stdio: ["inherit", "inherit", "inherit"] });
    process.exit(exitCode ?? 1);

# Copy build configuration from .env to GitHub Actions variables/secrets; --dry-run to preview
# (not a Bun script recipe: that parent would load .env.local into the child's environment)
github-env *args:
    bun --no-env-file run scripts/github-env.ts {{args}}

# Download CI build vX.Y.Z, sign it on Windows and replace its assets
sign-draft version: (release "sign-draft" version)

# Verify signatures, then publish or promote vX.Y.Z
publish-release version: (release "publish-release" version)

# Native installer: macOS universal DMG or Windows NSIS setup
[positional-arguments]
[script("bun")]
[extension(".ts")]
installer *args:
    const { exitCode } = Bun.spawnSync(["bun", "scripts/installer.ts", ...process.argv.slice(2)], { env: process.env, stdio: ["inherit", "inherit", "inherit"] });
    process.exit(exitCode ?? 1);

# Fetch the pinned portable NSIS compiler into target/tools
prepare-nsis:
    pwsh -NoLogo -NoProfile -File scripts/prepare-nsis.ps1

# Isolated installer and uninstaller test inside target/
test-installer:
    pwsh -NoLogo -NoProfile -File scripts/test-nsis.ps1
