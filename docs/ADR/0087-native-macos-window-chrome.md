# 0087: Native window chrome on macOS, and the icon that goes with it

- Status: Accepted
- Date: 2026-12-13
- Discussion: [#355](https://github.com/BerryUIKI/CowBot/issues/355) and [#356](https://github.com/BerryUIKI/CowBot/issues/356)
- Supersedes: None

## Context

The desktop window has always been drawn without native chrome:
`tauri.conf.json` sets `decorations: false`, and `desktop/src/TitleBar.tsx`
renders a title row with the app's own minimize, maximize, and close buttons on
the right. That is the Windows and Linux convention, and on those platforms it
works: the row is the drag surface, the buttons sit where a frameless window
puts them, and a skin can tint the whole row with `--chrome-bg`.

On macOS the same choice produces an app that reads as a Windows port. The
three buttons sit in the top-right corner next to the app's own inspector
icons, where macOS users expect nothing; the row is square; and the window has
hard corners because a borderless window is not the standard rounded
`NSWindow`. Two issues reported it as a P1 experience defect on macOS, one for
the chrome and one for the Dock icon, which has the same cause in a different
place: `icon.icns` was generated from a full-bleed square PNG, and macOS draws
a custom `.icns` exactly as it is, so CowBot's tile sat next to everyone else's
rounded app icon.

Neither can be fixed by drawing better in the webview. The traffic lights are
OS-owned controls with behaviour (Option-click, hover glyphs, fullscreen,
window tiling) that a hand-drawn row cannot reproduce, and the rounded window
shape belongs to the window server. Both have to come from AppKit.

## Decision

### 1. The chrome is per platform, chosen at build time by config

Tauri merges a platform config file over the base one (JSON Merge Patch), so
macOS gets its own override instead of a runtime branch:

- `desktop/src-tauri/tauri.conf.json` keeps `decorations: false` and is the
  Windows and Linux configuration.
- `desktop/src-tauri/tauri.macos.conf.json` sets `decorations: true`,
  `titleBarStyle: "Overlay"`, and `hiddenTitle: true` for the same `main`
  window. `Overlay` makes the title bar transparent over a full-size content
  view, so AppKit draws the traffic lights and the rounded frame while the
  webview still paints the whole window.

`TitleBar.tsx` learns which one it got from `desktop/src/platform.ts`
(`isTauri()` plus the user agent). On macOS it keeps the row as the drag region
and layout row but withholds its own buttons and the room they take: the
leading cell gains a `--traffic-light-inset` (78px), so the wordmark starts
after the traffic lights instead of under them. Everywhere else the class is
absent and nothing changes.

The check is a user agent rather than the Tauri OS plugin because it is one
boolean about a window that exists only in the app; `isTauri()` keeps a plain
browser preview, which has no native window at all, from claiming the inset and
leaving a gap with nothing in it.

### 2. The macOS bundle icon is generated on Apple's grid

`assets/brand/generate-macos-icon.py` composes the brand line mark into a
1024x1024 superellipse tile (824x824, power 5, Hermite cubics so the curvature
is continuous) on the light `#f4f3ee` ground, with transparent margins, and
writes `desktop/src-tauri/icons/icon.icns` from it. The shaped source SVG is
committed as `assets/brand/cowbot-icon-macos.svg` so the icon can be looked at
and re-exported without running the script.

Only the `.icns` changes. The Windows `.ico`, the square PNGs, and `icon.png`
stay square: that is correct on those platforms, `icon.png` is also the tray
icon, and a tray icon drawn as a rounded tile on a light ground would look
wrong against a dark menu bar.

The script uses only what ships with macOS (`sips` rasterises the SVG with its
alpha intact; `qlmanage` composited thumbnails on white, which silently turned
the margins opaque again), so regenerating the icon needs no Homebrew,
ImageMagick, or Python packages.

## Alternatives considered

- **Keep the custom chrome everywhere and draw macOS traffic lights in the
  webview.** Rejected: hover glyphs, Option-click, the fullscreen button, and
  window tiling are window-server behaviour. A drawing can look right and still
  be a different control, and the rounded window would still be missing.
- **`decorations: false` plus `titleBarStyle`.** Rejected: a transparent title
  bar still needs a decorated window; with decorations off there is no traffic
  light row to make transparent.
- **`titleBarStyle: "Transparent"` instead of `Overlay`.** Rejected: it leaves
  the content out from under the title bar, so the app would have to reserve a
  second, differently sized header for the OS height, which varies by macOS
  release. `Overlay` lets the existing 44px row be the drag surface.
- **A runtime `setDecorations(false)` call on Windows/Linux only.** Rejected:
  the platforms are known when the bundle is built, a config file says so
  without a startup side effect, and toggling decorations at runtime fights
  AppKit's fullscreen handling.
- **Tauri's `@tauri-apps/plugin-os` for the platform check.** Rejected as a
  dependency for one boolean; revisit if a second platform-specific behaviour
  needs it.
- **Rounded corners drawn in CSS on a transparent window.** Rejected: a
  transparent macOS window loses the native shadow and its traffic lights, and
  fullscreen still needs the real window.

## Consequences

- macOS gains the traffic lights, the rounded window, and the OS's own control
  behaviour; Windows and Linux are untouched, including their skin-tinted title
  row and the close-to-tray interception in `shell.rs`, which receives the same
  `CloseRequested` event from either kind of window.
- The title row's leading inset is now a platform token (`--traffic-light-inset`
  on `.titlebar.is-macos`). A skin that changes `--sidebar-width` does not
  change it, and a future macOS release that moves the traffic lights would
  need the number adjusted — the OS positions the buttons, so this only has to
  cover them.
- The Dock, Cmd-Tab, and Finder now show a rounded tile. The icon is a
  generated artifact: changing the brand mark means re-running the script,
  which is documented in `desktop/README.md`.
- The window-chrome fix is invisible to the Linux window icon, which still uses
  the square `icon.png`; that is intentional, and a Linux launcher's own
  theming is what rounds it if the desktop does.
- Windows chrome remains custom and unrounded, as it is there by convention.
