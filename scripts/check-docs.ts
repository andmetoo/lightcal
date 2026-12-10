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

/** Converts a Markdown heading to a GitHub-style anchor slug. */
export function slugifyHeading(heading: string): string {
  return heading
    .trim()
    .replace(/\s+#+\s*$/, "")
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/[`*_~]/g, "")
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s-]/gu, "")
    .trim()
    .replace(/ /g, "-");
}

/** Extracts all GitHub-style heading anchors from Markdown content, ignoring fenced code blocks. */
export function extractHeadingAnchors(content: string): Set<string> {
  const anchors = new Set<string>();
  const counts = new Map<string, number>();
  let fence: string | null = null;

  for (const line of content.split(/\r?\n/)) {
    const trimmed = line.trimStart();
    if (!fence) {
      const openMatch = /^(`{3,}|~{3,})/.exec(trimmed);
      if (openMatch) {
        fence = openMatch[1];
        continue;
      }
    } else {
      const marker = fence[0];
      const closeMatch = new RegExp(`^${marker}{${fence.length},}\\s*$`).exec(trimmed);
      if (closeMatch) {
        fence = null;
      }
      continue;
    }

    const headingMatch = /^#{1,6}\s+(.+)$/.exec(line);
    if (!headingMatch) continue;
    const base = slugifyHeading(headingMatch[1]);
    if (!base) continue;

    const seen = counts.get(base) ?? 0;
    counts.set(base, seen + 1);
    anchors.add(seen === 0 ? base : `${base}-${seen}`);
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
    const listedVersions = [...versionCol.matchAll(/`(\d+\.\d+\.\d+(?:[-+][^`]+)?)`/g)].map((m) => m[1]);
    if (crateNames.length === 0 || listedVersions.length === 0) return;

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
    // Windows checkouts may use CRLF; Git stores LF. Only spaces and tabs count.
    content.split(/\r?\n/).forEach((line, index) => {
      const number = index + 1;
      if (line !== line.trimEnd()) errors.push(`${name}:${number}: trailing whitespace`);
      for (const match of line.matchAll(link)) {
        const target = match[1].trim().replace(/^<|>$/g, "");
        if (scheme.test(target) || target.startsWith("//")) continue;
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
