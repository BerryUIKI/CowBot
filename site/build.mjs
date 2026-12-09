// Generates the landing page for every locale from one template and one
// content file per language. See docs/SITE.md.
//
//   node site/build.mjs              # writes site/dist/
//   node site/build.mjs --out tmp/x  # writes somewhere else

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..");
const siteUrl = "https://berryuiki.github.io/CowBot/";

/** Every published locale. `dir` is the output directory and the URL segment. */
const LOCALES = [
  { dir: "en", hreflang: "en", name: "English", ogLocale: "en_US" },
  { dir: "zh-CN", hreflang: "zh-Hans", name: "中文", ogLocale: "zh_CN" },
];

const defaultDir = LOCALES[0].dir;

// ---------- renderer ----------

function lookup(stack, dotted) {
  const parts = dotted.split(".");
  for (let i = stack.length - 1; i >= 0; i -= 1) {
    let value = stack[i];
    let found = true;
    for (const part of parts) {
      if (value && typeof value === "object" && Object.prototype.hasOwnProperty.call(value, part)) {
        value = value[part];
      } else {
        found = false;
        break;
      }
    }
    if (found) return value;
  }
  return undefined;
}

function renderBlock(text, stack, strict, where) {
  let out = "";
  let i = 0;
  while (i < text.length) {
    const open = text.indexOf("{{", i);
    if (open === -1) {
      out += text.slice(i);
      break;
    }
    out += text.slice(i, open);
    const close = text.indexOf("}}", open);
    if (close === -1) throw new Error(`unclosed placeholder in ${where}`);
    const token = text.slice(open + 2, close).trim();
    i = close + 2;

    if (token.startsWith("#")) {
      const key = token.slice(1).trim();
      const endToken = "{{/" + key + "}}";
      const end = text.indexOf(endToken, i);
      if (end === -1) throw new Error(`missing closing block for ${key} in ${where}`);
      out += renderList(text.slice(i, end), stack, key, strict, where);
      i = end + endToken.length;
      continue;
    }
    if (token.startsWith("/")) throw new Error(`unexpected closing block ${token} in ${where}`);

    const value = lookup(stack, token);
    if (value === undefined) {
      if (strict) throw new Error(`no value for ${token} in ${where}`);
      continue;
    }
    out += value === null ? "" : String(value);
  }
  return out;
}

function renderList(inner, stack, key, strict, where) {
  const value = lookup(stack, key);
  if (Array.isArray(value)) {
    return value
      .map((item, index) => {
        const scope = {
          _index: index,
          _num: index + 1,
          _first: index === 0,
          _last: index === value.length - 1,
          ...(item && typeof item === "object" ? item : {}),
        };
        return renderBlock(inner, stack.concat(scope), strict, `${where}:${key}[${index}]`);
      })
      .join("");
  }
  if (value === undefined || value === null || value === false || value === "" || value === 0) return "";
  if (typeof value === "object") return renderBlock(inner, stack.concat(value), strict, `${where}:${key}`);
  return renderBlock(inner, stack, strict, `${where}:${key}`);
}

function render(template, data, strict = true) {
  return renderBlock(template, [data], strict, "template.html");
}

// ---------- content ----------

function prepare(content, locale) {
  const data = structuredClone(content);

  data.approvals.policies = data.approvals.policies.map((policy, index) => ({
    ...policy,
    tabId: "tab-" + policy.id,
    panelId: "panel-" + policy.id,
    ariaSelected: index === 0 ? "true" : "false",
    tabindex: index === 0 ? 0 : -1,
    hiddenAttr: index === 0 ? "" : " hidden",
  }));

  data.roadmap.phases = data.roadmap.phases.map((phase) => ({
    ...phase,
    phaseClass: phase.stateClass === "is-current" ? "phase is-current" : "phase",
  }));

  data.meta.canonical = siteUrl + locale.dir + "/";
  data.meta.ogImage = siteUrl + "assets/brand/cowbot-icon.png";
  data.meta.alternates = LOCALES.map(
    (other) =>
      `    <link rel="alternate" hreflang="${other.hreflang}" href="${siteUrl}${other.dir}/" />\n` +
      `    <meta property="og:locale:alternate" content="${other.ogLocale}" />`
  )
    .concat(`    <link rel="alternate" hreflang="x-default" href="${siteUrl}${defaultDir}/" />`)
    .join("\n");

  return data;
}

function leafKeys(value, prefix, into) {
  if (Array.isArray(value)) {
    if (value.length) leafKeys(value[0], prefix + "[]", into);
    else into.push(prefix + "[]");
  } else if (value && typeof value === "object") {
    for (const key of Object.keys(value)) leafKeys(value[key], prefix ? `${prefix}.${key}` : key, into);
  } else {
    into.push(prefix);
  }
  return into;
}

function checkParity(locales) {
  const reference = leafKeys(locales[0].content, "", []).sort();
  let problems = 0;
  for (const locale of locales.slice(1)) {
    const keys = new Set(leafKeys(locale.content, "", []));
    const missing = reference.filter((key) => !keys.has(key));
    const extra = Array.from(keys)
      .filter((key) => !reference.includes(key))
      .sort();
    if (missing.length) {
      problems += missing.length;
      console.error(`${locale.dir}: missing keys\n  ${missing.join("\n  ")}`);
    }
    if (extra.length) {
      problems += extra.length;
      console.error(`${locale.dir}: unknown keys\n  ${extra.join("\n  ")}`);
    }
  }
  if (problems) throw new Error("locale files disagree");
}

// ---------- bootstrap ----------

function bootstrap() {
  const links = LOCALES.map(
    (locale) => `        <a class="choice" href="${locale.dir}/" hreflang="${locale.hreflang}">${locale.name}</a>`
  ).join("\n");
  const alternates = LOCALES.map(
    (locale) => `    <link rel="alternate" hreflang="${locale.hreflang}" href="${siteUrl}${locale.dir}/" />`
  )
    .concat(`    <link rel="alternate" hreflang="x-default" href="${siteUrl}${defaultDir}/" />`)
    .concat(`    <link rel="canonical" href="${siteUrl}${defaultDir}/" />`)
    .join("\n");

  return `<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>CowBot</title>
${alternates}
    <link rel="icon" href="assets/brand/cowbot-icon.svg" type="image/svg+xml" />
    <style>
      :root { color-scheme: light dark; }
      body { margin: 0; min-height: 100vh; display: grid; place-items: center;
        background: #f6f4ee; color: #1c1b17;
        font: 16px/1.5 ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif; }
      @media (prefers-color-scheme: dark) { body { background: #191814; color: #f0eee7; } }
      main { text-align: center; padding: 32px; }
      .brand { display: inline-flex; align-items: center; gap: 10px; margin-bottom: 18px;
        font-family: ui-serif, Georgia, serif; font-size: 1.6rem; font-weight: 700; color: inherit; text-decoration: none; }
      .brand img { width: 34px; height: 34px; }
      .lede { margin: 0 0 18px; opacity: 0.7; font-size: 0.95rem; }
      .choices { display: flex; gap: 12px; justify-content: center; }
      .choice { padding: 10px 18px; border: 1px solid currentColor; border-radius: 8px;
        color: inherit; text-decoration: none; font-weight: 600; }
      .choice:hover { background: currentColor; }
    </style>
  </head>
  <body>
    <main>
      <a class="brand" href="${defaultDir}/"><img src="assets/brand/cowbot-icon.svg" alt="" />CowBot</a>
      <p class="lede">Choose your language · 选择语言</p>
      <div class="choices">
${links}
      </div>
    </main>
    <script>
      (function () {
        var known = ${JSON.stringify(LOCALES.map((locale) => locale.dir))};
        var pick = null;
        try { pick = localStorage.getItem("cowbot-lang"); } catch (error) {}
        if (known.indexOf(pick) < 0) pick = null;
        if (!pick) {
          var langs = navigator.languages && navigator.languages.length
            ? navigator.languages
            : [navigator.language || ""];
          var chinese = false;
          for (var i = 0; i < langs.length; i += 1) {
            if (/^zh/i.test(String(langs[i]))) chinese = true;
          }
          pick = chinese ? "zh-CN" : "en";
        }
        if (known.indexOf(pick) >= 0) location.replace(pick + "/");
      })();
    </script>
  </body>
</html>
`;
}

// ---------- output ----------

function copy(from, to) {
  fs.mkdirSync(to, { recursive: true });
  for (const entry of fs.readdirSync(from, { withFileTypes: true })) {
    const source = path.join(from, entry.name);
    const target = path.join(to, entry.name);
    if (entry.isDirectory()) copy(source, target);
    else fs.copyFileSync(source, target);
  }
}

function write(target, contents) {
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, contents);
}

function build(outDir) {
  const template = fs.readFileSync(path.join(here, "template.html"), "utf8");
  const locales = LOCALES.map((locale) => ({
    ...locale,
    content: JSON.parse(fs.readFileSync(path.join(here, "content", `${locale.dir}.json`), "utf8")),
  }));

  checkParity(locales);

  fs.rmSync(outDir, { recursive: true, force: true });
  fs.mkdirSync(outDir, { recursive: true });

  for (const locale of locales) {
    const page = render(template, prepare(locale.content, locale));
    write(path.join(outDir, locale.dir, "index.html"), page);
    console.log(`  ${locale.dir}/index.html  ${(page.length / 1024).toFixed(1)} kB`);
  }

  write(path.join(outDir, "index.html"), bootstrap());
  console.log("  index.html (language bootstrap)");

  fs.copyFileSync(path.join(here, "styles.css"), path.join(outDir, "styles.css"));
  fs.copyFileSync(path.join(here, "main.js"), path.join(outDir, "main.js"));
  copy(path.join(repo, "assets", "brand"), path.join(outDir, "assets", "brand"));
  copy(path.join(repo, "docs", "assets"), path.join(outDir, "docs", "assets"));
  write(path.join(outDir, ".nojekyll"), "");
}

const args = process.argv.slice(2);
const outFlag = args.indexOf("--out");
const outDir = path.resolve(repo, outFlag === -1 ? path.join("site", "dist") : args[outFlag + 1]);

console.log("building site -> " + (path.relative(repo, outDir) || outDir));
build(outDir);
console.log("done");
