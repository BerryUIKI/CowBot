import { isTauri } from "@tauri-apps/api/core";

/**
 * Whether the webview runs inside CowBot's macOS window.
 *
 * The native window chrome — traffic lights at the left, the rounded window
 * shape — is enabled only by `src-tauri/tauri.macos.conf.json`, which the
 * macOS build merges over the base config. There is no window API that says
 * "this platform draws its own title bar", and adding the OS plugin for one
 * boolean would be a dependency for a check the user agent already answers.
 * `isTauri()` keeps a plain browser preview (which has no native window at
 * all) from claiming the inset and leaving a gap with no traffic lights in it.
 */
export const isMacOS = isTauri() && /Macintosh|Mac OS X/.test(navigator.userAgent);
