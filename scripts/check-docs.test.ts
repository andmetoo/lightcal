import { describe, expect, test } from "bun:test";
import {
  checkThirdPartyNotices,
  extractHeadingAnchors,
  extractLinkDestination,
  parseLockfilePackages,
  slugifyHeading,
  stripInlineCode,
} from "./check-docs.ts";

describe("heading anchor validation", () => {
  test("slugifies GitHub-style headings including underscores and combining marks", () => {
    expect(slugifyHeading("Sign a release from Windows")).toBe("sign-a-release-from-windows");
    expect(slugifyHeading("Update-check default follow-up")).toBe("update-check-default-follow-up");
    expect(slugifyHeading("`Cargo.toml` and [links](README.md)")).toBe("cargotoml-and-links");
    expect(slugifyHeading("`LIGHTCAL_DATA_DIR`")).toBe("lightcal_data_dir");
    expect(slugifyHeading("Cafe\u0301\tguide")).toBe("cafe\u0301-guide");
  });

  test("ignores nested fences, avoids inline triple-backtick false fences, and resolves duplicate collisions", () => {
    const md = [
      "# Overview",
      "```inline``` text at line start is not a fence",
      "## After inline",
      "````markdown",
      "```sh",
      "# not a heading",
      "```",
      "# still inside outer fence",
      "````",
      "## Notes 1",
      "## Notes",
      "## Notes",
    ].join("\n");
    const anchors = extractHeadingAnchors(md);
    expect(anchors.has("overview")).toBe(true);
    expect(anchors.has("after-inline")).toBe(true);
    expect(anchors.has("not-a-heading")).toBe(false);
    expect(anchors.has("still-inside-outer-fence")).toBe(false);
    expect(anchors.has("notes-1")).toBe(true);
    expect(anchors.has("notes")).toBe(true);
    expect(anchors.has("notes-2")).toBe(true);
  });

  test("strips inline code spans atomically per CommonMark and extracts link destinations without titles", () => {
    expect(stripInlineCode("Use `[demo](missing.md)` or [real](README.md)")).toContain("[real](README.md)");
    expect(stripInlineCode("Use `[demo](missing.md)` or [real](README.md)")).not.toContain("missing.md");
    const nestedTicks = stripInlineCode("Use `` ``` `` and [broken](missing.md) and `secret`");
    expect(nestedTicks).toContain("[broken](missing.md)");
    expect(nestedTicks).not.toContain("secret");
    expect(extractLinkDestination('docs/macos.md#section "macOS guide"')).toBe("docs/macos.md#section");
    expect(extractLinkDestination("<docs/my file.md> 'Title'")).toBe("docs/my file.md");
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

  test("reports drifted, missing, and unbackticked crate versions", () => {
    const notices = [
      "| Crate | Version | License |",
      "| --- | --- | --- |",
      "| `tray-icon` | `0.26.1` | `MIT` |",
      "| `nonexistent-crate` | `1.0.0` | `MIT` |",
      "| `skrifa` | 0.50.0 | `MIT` |",
    ].join("\n");
    const errors = checkThirdPartyNotices(notices, parseLockfilePackages(sampleLock));
    expect(errors).toEqual([
      "THIRD_PARTY_NOTICES.md:3: crate 'tray-icon' lists version '0.26.1', but Cargo.lock has [0.27.0]",
      "THIRD_PARTY_NOTICES.md:4: crate 'nonexistent-crate' is not present in Cargo.lock",
      "THIRD_PARTY_NOTICES.md:5: crate row is missing a backticked semver version",
    ]);
  });
});
