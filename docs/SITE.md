# Website

The landing page lives in `site/` and is published to GitHub Pages from the
`gh-pages` branch. Content is generated from one source per locale, so the same
page exists in English and Simplified Chinese and a visitor lands on the one
their browser asks for.

## Source layout

| Path | What it is |
| --- | --- |
| `site/template.html` | The page markup, once. All copy is a placeholder. |
| `site/content/en.json` | English copy: every string the page shows. |
| `site/content/zh-CN.json` | Simplified Chinese copy, same keys. |
| `site/styles.css` | Styles, shared by every locale (`../styles.css` from a locale page). |
| `site/main.js` | Behaviour: release lookup, approval demo, theme, reveals, language switch. |
| `site/build.mjs` | The generator. Reads the template plus the locale files, writes the pages. |

Generated output goes to `site/dist/` and is never committed:

```
site/dist/
  index.html          # language bootstrap
  en/index.html
  zh-CN/index.html
  pricing/index.html  # English-only legal and pricing pages
  terms/index.html
  privacy/index.html
  refunds/index.html
  styles.css
  main.js
```

Locale pages reference `../styles.css`, `../main.js`, and `../assets/...`, so the
shared files exist once and the assets keep their repository paths.

## Build

```bash
node site/build.mjs            # writes site/dist/
node site/build.mjs --out tmp/ # writes somewhere else
```

No dependencies; Node 18 or newer is enough. The renderer understands two
placeholders: `{{key}}` inserts a value verbatim (copy may contain HTML), and
`{{#key}} ... {{/key}}` repeats a block once per array item, or once for a
plain object.

## Pricing and legal pages

The four pages a payment provider reviews live at their own paths, outside the
locale tree:

| Page | Content | URL |
| --- | --- | --- |
| Pricing | `site/content/pages/pricing.json` | `/pricing/` |
| Terms of Service | `site/content/pages/terms.json` | `/terms/` |
| Privacy Policy | `site/content/pages/privacy.json` | `/privacy/` |
| Refund Policy | `site/content/pages/refunds.json` | `/refunds/` |

They share `site/template-page.html` and the same renderer, and are published in
English only — one legal wording beats four translations that drift apart. Any
`*.json` dropped into `content/pages/` becomes `dist/<slug>/index.html`, so a
fifth page needs no build change. Each file declares `meta.path` (for the
canonical URL), `meta.nav` (the top links, with `current: true` on itself), a
`doc` block, optional `plans[]`, and `sections[]` of `paragraphs` and `items`.

Placeholders still in brackets are real gaps, not styling:

- `[price]`, `[billing period]` — the hosted plan is not priced yet, and the page
  says so in plain words. Nobody can be charged while a bracket is showing.
- `[legal entity name]`, `[governing law / jurisdiction]`, `[contact email]`
  (terms, privacy, refunds) — the seller's registered name, the venue for
  disputes, and the address customers write to.

Replace them in the JSON, rebuild, and the same strings land on every page that
uses them. The main site footer links all four pages through the localized
`footer.legal*` keys, so every locale keeps a route to them.

## Publish

```bash
bash site/publish.sh            # builds, assembles, pushes gh-pages
bash site/publish.sh --dry-run  # assembles into tmp/gh-pages/ and stops
```

`publish.sh` runs the build, copies the generated pages, `assets/brand`,
`docs/assets`, and `.nojekyll` into a fresh orphan branch, and force-pushes it.
The force push is the publishing mechanism for that branch — it is rewritten
whole from the sources every time, and no other history lives there. This is the
one exception to the no-force-push rule; it applies to `gh-pages` only.

## Which locale a visitor gets

`site/dist/index.html` is a bootstrap. It reads `localStorage["cowbot-lang"]` if
a visitor picked a language before; otherwise it walks `navigator.languages`
through the `match` list of each published locale: exact tag first (`pt-br`,
`zh-hk`, `es-mx`, `in`), then the bare language prefix (`pt`, `es`, `zh`), and
finally English. Chinese splits by script: `zh`, `zh-CN`, `zh-SG` go to
Simplified, `zh-TW`, `zh-HK`, `zh-MO` to Traditional. Latin American Spanish
tags (`es-MX`, `es-AR`, `es-419`, …) go to `es-419`; a plain `es` or `es-ES`
goes to `es-ES`; `pt-PT` falls back to `pt-BR`. Pages declare `hreflang`
alternates and a canonical URL, and the bootstrap shows plain links for
visitors with JavaScript off.

The header carries one switch: a `<select>` built at generation time from every
published locale. Changing it writes the tag to `cowbot-lang` and jumps to that
directory, which is what makes the choice stick across visits.

## Adding a language

Every locale is a directory plus a content file. The catalog in
`site/build.mjs` (`CATALOG`) lists all thirteen tags the desktop app speaks,
but **only locales whose `site/content/<tag>.json` exists are published**; the
build prints the rest as "not published yet". So:

1. Copy `site/content/en.json` to `site/content/<tag>.json` (ASCII tag, matching
   the directory name, e.g. `hi` or `es-419`) and translate the values. Keep the
   keys untouched; the build fails loudly on a missing key.
2. Run `node site/build.mjs`. The locale directory, its `hreflang` alternates,
   and its `<option>` in the header select appear on their own. If the tag is
   new to the site, add one line to `CATALOG` with its `hreflang`, display name,
   `ogLocale`, and `match` list.

Terminology: take the desktop's words, not fresh ones. The `desktop/src/i18n/`
files already fix how crew, approval, plan, workspace, and task are said in every
language the app ships, and the site must not invent a second vocabulary for the
same product.

Long labels need the layout checked, not just the translation: the header nav
must stay on one line (Japanese and German labels are wider than English), and
`h1` must not break mid-word (German compounds and Devanagari matras are the
usual offenders). `styles.css` carries per-script line-height and measure rules
for `hi`, `ja`, `zh-CN`, `zh-TW`, and `de`.

## Checks before publishing

- `node site/build.mjs` and open `site/dist/index.html` — the bootstrap should
  land on the browser's language. Spot-check a few tags with
  `chrome --headless --lang=xx-XX --dump-dom http://127.0.0.1:8123/` and compare
  the `<html lang>` it lands on.
- Every locale page renders the release version and resolves a real asset URL.
- A screenshot of each locale at 1440 and 390 wide is the fastest way to catch a
  layout break that only one language's string lengths produce.
