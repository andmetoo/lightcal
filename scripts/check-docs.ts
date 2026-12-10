// Check repository Markdown links, local heading anchors, trailing whitespace,
// final newlines, and THIRD_PARTY_NOTICES.md crate versions against Cargo.lock.
import { existsSync, readFileSync, statSync } from "node:fs";
import { dirname, isAbsolute, relative, resolve, sep } from "node:path";

/** Percent-decodes a link path; a malformed escape is kept literally, like Python's unquote. */
export function decodePath(path: string): string {
  return path.replace(/(?:%[0-9a-f]{2})+/gi, (run) => {
    try {
      return decodeURIComponent(run);
    } catch {
      return run;
    }
  });
}

/** Matches a CommonMark fenced code block opening (<= 3 leading spaces; backtick info has no backticks). */
function matchFenceOpen(line: string): string | null {
  const match = /^ {0,3}(`{3,}(?=[^`]*$)|~{3,})/.exec(line);
  return match ? match[1] : null;
}

/** Checks whether a line closes the active CommonMark fenced code block. */
function isFenceClose(line: string, fence: string): boolean {
  const stripped = line.replace(/^ {0,3}/, "").trimEnd();
  if (stripped.length < fence.length) return false;
  const marker = fence[0];
  for (let i = 0; i < stripped.length; i++) {
    if (stripped[i] !== marker) return false;
  }
  return true;
}

/** Strips CommonMark inline backtick code spans so code examples are not scanned as links. */
export function stripInlineCode(line: string): string {
  let out = "";
  let i = 0;
  while (i < line.length) {
    if (line[i] !== "`") {
      out += line[i++];
      continue;
    }
    let openEnd = i;
    while (openEnd < line.length && line[openEnd] === "`") openEnd++;
    const tickCount = openEnd - i;

    let j = openEnd;
    let closeEnd = -1;
    while (j < line.length) {
      if (line[j] !== "`") {
        j++;
        continue;
      }
      let runEnd = j;
      while (runEnd < line.length && line[runEnd] === "`") runEnd++;
      if (runEnd - j === tickCount) {
        closeEnd = runEnd;
        break;
      }
      j = runEnd;
    }

    if (closeEnd !== -1) {
      out += " ".repeat(closeEnd - i);
      i = closeEnd;
    } else {
      out += line.slice(i, openEnd);
      i = openEnd;
    }
  }
  return out;
}

/** Extracts the link destination from inside `(...)`, ignoring optional Markdown link titles. */
export function extractLinkDestination(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed.startsWith("<")) {
    const end = trimmed.indexOf(">");
    if (end > 1) return trimmed.slice(1, end);
  }
  const space = trimmed.search(/\s/);
  return space === -1 ? trimmed : trimmed.slice(0, space);
}

/** Converts a Markdown heading to a GitHub-style anchor slug. */
export function slugifyHeading(heading: string): string {
  return heading
    .trim()
    .replace(/\s+#+\s*$/, "")
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/[`*~]/g, "")
    .toLowerCase()
    .replace(/[^\p{L}\p{M}\p{N}_\s-]/gu, "")
    .trim()
    .replace(/[ \t]/g, "-");
}

/** Extracts all GitHub-style heading anchors from Markdown content, ignoring fenced code blocks. */
export function extractHeadingAnchors(content: string): Set<string> {
  const anchors = new Set<string>();
  const counts = new Map<string, number>();
  let fence: string | null = null;

  for (const line of content.split(/\r?\n/)) {
    if (!fence) {
      const opened = matchFenceOpen(line);
      if (opened) {
        fence = opened;
        continue;
      }
    } else {
      if (isFenceClose(line, fence)) {
        fence = null;
      }
      continue;
    }

    const headingMatch = /^#{1,6}\s+(.+)$/.exec(line);
    if (!headingMatch) continue;
    const base = slugifyHeading(headingMatch[1]);
    if (!base) continue;

    let candidate = base;
    if (anchors.has(candidate)) {
      let suffix = counts.get(base) ?? 1;
      while (anchors.has(`${base}-${suffix}`)) suffix++;
      candidate = `${base}-${suffix}`;
      counts.set(base, suffix + 1);
    } else {
      counts.set(base, 1);
    }
    anchors.add(candidate);
  }
  return anchors;
}

/** Parses Cargo.lock into a map of crate name -> locked versions. */
export function parseLockfilePackages(lockContent: string): Map<string, Set<string>> {
  const packages = new Map<string, Set<string>>();
  for (const block of lockContent.split(/(?:^|\r?\n)\[\[package\]\]\r?\n/).slice(1)) {
    const name = /^name = "([^"]+)"/m.exec(block)?.[1];
    const version = /^version = "([^"]+)"/m.exec(block)?.[1];
    if (!name || !version) continue;
    let versions = packages.get(name);
    if (!versions) {
      versions = new Set();
      packages.set(name, versions);
    }
    versions.add(version);
  }
  return packages;
}

/** Verifies every crate version listed in THIRD_PARTY_NOTICES.md exists in Cargo.lock. */
export function checkThirdPartyNotices(
  noticesContent: string,
  lockPackages: Map<string, Set<string>>,
  fileName = "THIRD_PARTY_NOTICES.md",
): string[] {
  const errors: string[] = [];
  noticesContent.split(/\r?\n/).forEach((line, index) => {
    const number = index + 1;
    const match = /^\|\s*([^|]+?)\s*\|\s*([^|]+?)\s*\|/.exec(line);
    if (!match) return;
    const crateCol = match[1].trim();
    const versionCol = match[2].trim();
    if (crateCol === "Crate" || /^-+$/.test(crateCol.replace(/\s+/g, ""))) return;

    const crateNames = [...crateCol.matchAll(/`([^`]+)`/g)].map((m) => m[1]);
    if (crateNames.length === 0) return;
    const listedVersions = [...versionCol.matchAll(/`(\d+\.\d+\.\d+(?:[-+][^`]+)?)`/g)].map((m) => m[1]);
    if (listedVersions.length === 0) {
      errors.push(`${fileName}:${number}: crate row is missing a backticked semver version`);
      return;
    }

    for (const crateName of crateNames) {
      const actual = lockPackages.get(crateName);
      if (!actual || actual.size === 0) {
        errors.push(`${fileName}:${number}: crate '${crateName}' is not present in Cargo.lock`);
        continue;
      }
      for (const version of listedVersions) {
        if (!actual.has(version)) {
          const sorted = [...actual].sort().join(", ");
          errors.push(
            `${fileName}:${number}: crate '${crateName}' lists version '${version}', but Cargo.lock has [${sorted}]`,
          );
        }
      }
    }
  });
  return errors;
}

export function runDocsCheck(root = resolve(import.meta.dir, "..")): { checked: number; errors: string[] } {
  // Include untracked files while respecting ignore rules.
  const listed = Bun.spawnSync(["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"], { cwd: root });
  if (listed.exitCode !== 0) throw new Error(listed.stderr.toString());
  const paths = [...new Set(listed.stdout.toString().split("\0").filter(Boolean))].sort();

  const errors: string[] = [];
  let checked = 0;
  const link = /!?\[[^\]]*\]\(([^)]+)\)/g;
  const scheme = /^[a-z][a-z0-9+.-]*:/i;
  const anchorsByPath = new Map<string, Set<string>>();

  const getAnchors = (filePath: string): Set<string> => {
    let cached = anchorsByPath.get(filePath);
    if (!cached) {
      cached = extractHeadingAnchors(readFileSync(filePath, "utf8"));
      anchorsByPath.set(filePath, cached);
    }
    return cached;
  };

  for (const name of paths) {
    const path = resolve(root, name);
    if (!name.toLowerCase().endsWith(".md") || !existsSync(path) || !statSync(path).isFile()) continue;
    checked++;
    const content = readFileSync(path, "utf8");
    anchorsByPath.set(path, extractHeadingAnchors(content));
    let fence: string | null = null;
    // Windows checkouts may use CRLF; Git stores LF. Only spaces and tabs count.
    content.split(/\r?\n/).forEach((line, index) => {
      const number = index + 1;
      if (line !== line.trimEnd()) errors.push(`${name}:${number}: trailing whitespace`);
      if (!fence) {
        const opened = matchFenceOpen(line);
        if (opened) {
          fence = opened;
          return;
        }
      } else {
        if (isFenceClose(line, fence)) {
          fence = null;
        }
        return;
      }

      const scannable = stripInlineCode(line);
      for (const match of scannable.matchAll(link)) {
        const target = extractLinkDestination(match[1]);
        if (!target || scheme.test(target) || target.startsWith("//")) continue;
        const [withoutFragment, rawFragment] = target.split("#", 2);
        const local = withoutFragment.split("?")[0];
        const destination = local ? resolve(dirname(path), decodePath(local)) : path;
        const fromRoot = relative(root, destination);
        if (fromRoot === ".." || fromRoot.startsWith(`..${sep}`) || isAbsolute(fromRoot)) {
          errors.push(`${name}:${number}: link leaves repository: ${target}`);
          continue;
        }
        if (!existsSync(destination)) {
          errors.push(`${name}:${number}: missing link target: ${target}`);
          continue;
        }
        if (rawFragment && destination.toLowerCase().endsWith(".md") && statSync(destination).isFile()) {
          const anchor = decodePath(rawFragment).toLowerCase();
          if (!getAnchors(destination).has(anchor)) {
            errors.push(`${name}:${number}: missing heading anchor: ${target}`);
          }
        }
      }
    });
    if (content && !content.endsWith("\n")) errors.push(`${name}: missing final newline`);
  }

  const noticesPath = resolve(root, "THIRD_PARTY_NOTICES.md");
  const lockPath = resolve(root, "Cargo.lock");
  if (existsSync(noticesPath) && existsSync(lockPath)) {
    const lockPackages = parseLockfilePackages(readFileSync(lockPath, "utf8"));
    errors.push(...checkThirdPartyNotices(readFileSync(noticesPath, "utf8"), lockPackages));
  }

  return { checked, errors };
}

if (import.meta.main) {
  const { checked, errors } = runDocsCheck();
  for (const error of errors) console.log(error);
  console.log(`Checked ${checked} Markdown files and THIRD_PARTY_NOTICES.md; ${errors.length} errors.`);
  console.log("External URLs are not validated.");
  process.exit(errors.length ? 1 : 0);
}
