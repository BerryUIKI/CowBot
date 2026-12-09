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
a visitor picked a language before; otherwise `navigator.languages`, mapping any
`zh`, `zh-CN`, `zh-Hans`, `zh-TW` to Simplified Chinese and everything else to
English. It then replaces the location with the matching directory. Pages
declare `hreflang` alternates and a canonical URL, and the bootstrap shows plain
links for visitors with JavaScript off.

The header carries one switch: it links to the other locale and writes
`cowbot-lang` on click, which is what makes the choice stick across visits.

## Adding a language

1. Copy `site/content/en.json` to `site/content/<tag>.json` (ASCII tag, matching
   the directory name, e.g. `ja` or `pt-BR`) and translate the values. Keep the
   keys untouched; the build fails loudly on a missing key.
2. Add the tag to `LOCALES` in `site/build.mjs` with its display name and
   `hreflang` value. The bootstrap and the alternates update themselves.
3. Add the new locale to `site/content/en.json`'s `lang.*` siblings only if the
   header switch needs a third option; the switch links to the next locale, so
   more than two locales should turn it into a select first.

Terminology: take the desktop's words, not fresh ones. `desktop/src/i18n/zh-CN.ts`
already fixes how crew, approval, plan, workspace, and task are said in Chinese,
and the site must not invent a second vocabulary for the same product.

## Checks before publishing

- `node site/build.mjs` and open `site/dist/index.html` — the bootstrap should
  land on the browser's language.
- Both locale pages render the release version and resolve a real asset URL.
- A screenshot of each locale at 1440 and 390 wide is the fastest way to catch a
  layout break that only one language's string lengths produce.
