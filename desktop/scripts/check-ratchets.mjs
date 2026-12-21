// Source-size and suppression ratchets (ADR-0095).
//
// Reads `ratchets.json` at the repository root and fails when a tracked
// source file grows past its line cap, a TypeScript suppression comment or
// explicit `any` annotation appears, or the Rust `#[allow(...)]` count moves
// away from the pinned total. Caps can only go down: lower a file's cap after
// a split and never raise it to let new code in.
//
// Tracked files only (`git ls-files`), generated types and i18n catalogues
// exempt from the line cap. Run from anywhere: `node desktop/scripts/check-ratchets.mjs`.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const budget = JSON.parse(readFileSync(join(root, "ratchets.json"), "utf8"));

const SOURCE_EXTENSIONS = [".rs", ".inc", ".ts", ".tsx", ".js", ".mjs", ".css", ".sql"];
const LINE_CAP_EXEMPT = [
  /^desktop\/src\/generated\//,
  /^desktop\/src\/i18n\/[a-z]{2}(-[A-Z]{2}|-[0-9]{3})?\.ts$/,
];
const TS_SOURCE = /^desktop\/src\/.*\.tsx?$/;
const TS_EXEMPT = [/^desktop\/src\/generated\//];

// Tracked files only: a new file enters the budget when it is staged or
// committed, which is how CI and `pnpm run check:ratchets` see it.
const tracked = execFileSync("git", ["ls-files", "-z", "--cached"], {
  cwd: root,
  encoding: "utf8",
})
  .split("\0")
  .filter(Boolean);

const failures = [];

// --- Per-file line caps ---
const lineCaps = budget.line_caps ?? {};
const defaultCap = budget.default_line_cap ?? 1000;
const now = new Map();
for (const file of tracked) {
  if (!SOURCE_EXTENSIONS.some((ext) => file.endsWith(ext))) continue;
  if (LINE_CAP_EXEMPT.some((pattern) => pattern.test(file))) continue;
  const lines = readFileSync(join(root, file), "utf8").split("\n").length;
  // A trailing newline makes split() return one extra empty element.
  const count = readFileSync(join(root, file), "utf8").endsWith("\n") ? lines - 1 : lines;
  now.set(file, count);
  const cap = lineCaps[file] ?? defaultCap;
  if (count > cap) {
    failures.push(`${file}: ${count} lines, cap ${cap}`);
  }
}
for (const file of Object.keys(lineCaps)) {
  if (!now.has(file)) {
    failures.push(`${file}: listed in ratchets.json but is not a tracked source file`);
  }
}

// --- TypeScript suppressions and explicit `any` ---
const TS_SUPPRESSION = /\/\/\s*@ts-(?:nocheck|ignore|expect-error)\b/;
const TS_ANY = /(?<![\w$.])any(?![\w$])/;
let suppressions = 0;
let anyAnnotations = 0;
for (const file of tracked) {
  if (!TS_SOURCE.test(file)) continue;
  if (TS_EXEMPT.some((pattern) => pattern.test(file))) continue;
  const text = readFileSync(join(root, file), "utf8");
  for (const line of text.split("\n")) {
    const code = line.replace(/\/\/.*$/, "").replace(/\/\*.*?\*\//g, "");
    if (TS_SUPPRESSION.test(line)) suppressions += 1;
    // `any` as a type annotation: `: any`, `as any`, `<any>`, `any[]`, `Array<any>`, `Record<string, any>`.
    if (/(?::\s*any\b|\bas\s+any\b|<\s*any\s*>|\bany\s*\[\]|<any\b|,\s*any\s*[,>])/.test(code)) {
      anyAnnotations += 1;
    }
  }
}
const pinnedSuppressions = budget.pins?.ts_suppressions ?? 0;
const pinnedAny = budget.pins?.ts_any_annotations ?? 0;
if (suppressions !== pinnedSuppressions) {
  failures.push(`TypeScript suppressions: ${suppressions}, pinned ${pinnedSuppressions}`);
}
if (anyAnnotations !== pinnedAny) {
  failures.push(`TypeScript explicit any annotations: ${anyAnnotations}, pinned ${pinnedAny}`);
}

// --- Rust `#[allow(...)]` count ---
let allows = 0;
for (const file of tracked) {
  if (!file.endsWith(".rs")) continue;
  const text = readFileSync(join(root, file), "utf8");
  allows += (text.match(/#\[\s*allow\s*\(/g) ?? []).length;
}
const pinnedAllows = budget.pins?.rust_allows ?? 0;
if (allows !== pinnedAllows) {
  failures.push(`Rust #[allow(...)] attributes: ${allows}, pinned ${pinnedAllows}`);
}

if (failures.length > 0) {
  console.error("Source ratchets failed:");
  for (const failure of failures) console.error(`  - ${failure}`);
  process.exit(1);
}
console.log(
  `Source ratchets ok: ${now.size} files under cap, ${suppressions} TS suppressions, ${anyAnnotations} any annotations, ${allows} Rust allows`,
);
