import { describe, expect, test } from "bun:test";
import {
  checkThirdPartyNotices,
  extractHeadingAnchors,
  parseLockfilePackages,
  slugifyHeading,
} from "./check-docs.ts";

describe("heading anchor validation", () => {
  test("slugifies GitHub-style headings", () => {
    expect(slugifyHeading("Sign a release from Windows")).toBe("sign-a-release-from-windows");
    expect(slugifyHeading("Update-check default follow-up")).toBe("update-check-default-follow-up");
    expect(slugifyHeading("`Cargo.toml` and [links](README.md)")).toBe("cargotoml-and-links");
    expect(slugifyHeading("Tag workflow configuration")).toBe("tag-workflow-configuration");
  });

  test("ignores nested fenced code blocks and handles duplicate headings", () => {
    const md = [
      "# Overview",
      "````markdown",
      "```sh",
      "# not a heading",
      "```",
      "# still inside outer fence",
      "````",
      "## Notes",
      "## Notes",
    ].join("\n");
    const anchors = extractHeadingAnchors(md);
    expect(anchors.has("overview")).toBe(true);
    expect(anchors.has("not-a-heading")).toBe(false);
    expect(anchors.has("still-inside-outer-fence")).toBe(false);
    expect(anchors.has("notes")).toBe(true);
    expect(anchors.has("notes-1")).toBe(true);
  });
});

describe("THIRD_PARTY_NOTICES.md lockfile sync", () => {
  const sampleLock = [
    "[[package]]",
    'name = "tray-icon"',
    'version = "0.27.0"',
    "",
    "[[package]]",
    'name = "skrifa"',
    'version = "0.44.0"',
    "",
    "[[package]]",
    'name = "skrifa"',
    'version = "0.50.0"',
  ].join("\n");

  test("passes when listed versions match Cargo.lock", () => {
    const notices = [
      "| Crate | Version | License |",
      "| --- | --- | --- |",
      "| `tray-icon` | `0.27.0` | `MIT` |",
      "| `skrifa` | `0.50.0`; `0.44.0` (through Slint) | `MIT` |",
    ].join("\n");
    expect(checkThirdPartyNotices(notices, parseLockfilePackages(sampleLock))).toEqual([]);
  });

  test("reports drifted or missing crate versions", () => {
    const notices = [
      "| Crate | Version | License |",
      "| --- | --- | --- |",
      "| `tray-icon` | `0.26.1` | `MIT` |",
      "| `nonexistent-crate` | `1.0.0` | `MIT` |",
    ].join("\n");
    const errors = checkThirdPartyNotices(notices, parseLockfilePackages(sampleLock));
    expect(errors).toEqual([
      "THIRD_PARTY_NOTICES.md:3: crate 'tray-icon' lists version '0.26.1', but Cargo.lock has [0.27.0]",
      "THIRD_PARTY_NOTICES.md:4: crate 'nonexistent-crate' is not present in Cargo.lock",
    ]);
  });
});
