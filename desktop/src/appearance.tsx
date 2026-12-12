import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

import {
  deleteCustomSkin as removeCustomSkin,
  exportSkinFile as exportSkin,
  getAppearance,
  importSkinFile as importSkin,
  parseSkinText,
  setActiveSkin as persistActiveSkin,
  setAppearanceMode,
  upsertCustomSkin,
} from "./api";
import {
  textureLayer,
  type CustomSkin,
  type FontId,
  type RadiusId,
} from "./customSkin";
import type { AppearanceView, SkinMode } from "./types";

/**
 * Interface skins.
 *
 * A skin is a visual style (like a browser theme) and every skin ships a light
 * and a dark palette; the mode — light, dark, or follow the system — is a
 * separate axis. Both are device-local and stored in `config.json`.
 *
 * The palette is applied as inline custom properties on `<html>` rather than
 * through CSS selector blocks: `:root`, `[data-skin]` and `[data-mode]` all
 * have the same specificity, so switching from a custom skin back to a built-in
 * one would otherwise leave stale overrides behind. One code path that first
 * removes every key it wrote keeps switching clean.
 *
 * The saved choice is cached in localStorage so the first paint after a restart
 * already uses the right palette; `index.html` reads the same cache before the
 * bundle loads. The cache is only a hint — the backend always wins.
 */

export type SkinId =
  | "cowbot"
  | "mono"
  | "terminal"
  | "meadow"
  | "ocean"
  | "sepia";

export type ResolvedMode = "light" | "dark";

/** One skin's two palettes. Missing keys fall back to the CowBot values in CSS. */
export interface SkinDefinition {
  id: SkinId;
  /** English name; the same in every locale. */
  name: string;
  light: Record<string, string>;
  dark: Record<string, string>;
}

const CACHE_KEY = "cowbot.appearance";

const sansStack =
  '"Segoe UI Variable Text", "Segoe UI", system-ui, -apple-system, "Helvetica Neue", sans-serif';
const serifStack =
  '"Iowan Old Style", "Palatino Linotype", Palatino, Georgia, "Times New Roman", serif';
const terminalStack =
  '"SF Mono", ui-monospace, "Cascadia Code", Menlo, Consolas, "Liberation Mono", monospace';

function hexToRgb(hex: string): string {
  const value = hex.replace("#", "");
  const r = parseInt(value.slice(0, 2), 16);
  const g = parseInt(value.slice(2, 4), 16);
  const b = parseInt(value.slice(4, 6), 16);
  return `${r} ${g} ${b}`;
}

/** Expand `--ink` into `--ink-rgb` so translucent rules follow the skin. */
function withRgbCompanions(tokens: Record<string, string>): Record<string, string> {
  const out: Record<string, string> = { ...tokens };
  for (const key of ["--ink", "--ink-raised", "--paper", "--brass", "--sage", "--danger"]) {
    const value = tokens[key];
    if (value && /^#[0-9a-fA-F]{6}$/.test(value)) {
      out[`${key}-rgb`] = hexToRgb(value);
    }
  }
  return out;
}

export const skins: SkinDefinition[] = [
  {
    id: "cowbot",
    name: "CowBot",
    light: withRgbCompanions({
      "--ink": "#faf8f2",
      "--ink-panel": "#ffffff",
      "--ink-raised": "#f1eee5",
      "--ink-hover": "#e8e4d8",
      "--paper": "#272622",
      "--paper-dim": "#5f5a4f",
      "--paper-faint": "#6f6a5e",
      "--brass": "#8a6320",
      "--brass-ink": "#fffaf0",
      "--sage": "#5d7350",
      "--danger": "#a4472f",
      "--danger-strong": "#b04a34",
      "--danger-contrast": "#ffffff",
      "--warning": "#8a6320",
      "--chrome-bg": "#f3efe5",
      "--chrome-bg-deep": "#e9e4d7",
      "--icon-tile": "#ffffff",
      "--scrim": "rgb(39 38 34 / 0.35)",
      "--shadow-rgb": "39 38 34",
      "--chart-messages": "#2f6fd0",
      "--chart-memory": "#7d8288",
      "--chart-system": "#a67c1f",
      "--chart-tools": "#b4622b",
      "--chart-buffer": "#d9d4c6",
      "--role-user": "#2f6fd0",
      "--chrome-bg-rgb": hexToRgb("#f3efe5"),
      "--chrome-bg-deep-rgb": hexToRgb("#e9e4d7"),
    }),
    dark: withRgbCompanions({
      "--ink": "#272622",
      "--ink-panel": "#242320",
      "--ink-raised": "#2e2c27",
      "--ink-hover": "#35322c",
      "--paper": "#f0eee7",
      "--paper-dim": "#b8b3a7",
      "--paper-faint": "#9a9488",
      "--brass": "#c9a66b",
      "--brass-ink": "#24221d",
      "--sage": "#9aa88f",
      "--danger": "#d0907f",
      "--danger-strong": "#c24b3a",
      "--danger-contrast": "#ffffff",
      "--warning": "#d8b679",
      "--chrome-bg": "#2b2924",
      "--chrome-bg-deep": "#262521",
      "--icon-tile": "#f4f3ee",
      "--scrim": "rgb(0 0 0 / 0.55)",
      "--shadow-rgb": "0 0 0",
      "--chart-messages": "#5b9dff",
      "--chart-memory": "#a3a8ad",
      "--chart-system": "#d9b45f",
      "--chart-tools": "#d9854d",
      "--chart-buffer": "#4b4a46",
      "--role-user": "#9db8d8",
      "--chrome-bg-rgb": hexToRgb("#2b2924"),
      "--chrome-bg-deep-rgb": hexToRgb("#262521"),
    }),
  },
  {
    id: "mono",
    name: "Mono",
    light: withRgbCompanions({
      "--ink": "#ffffff",
      "--ink-panel": "#ffffff",
      "--ink-raised": "#f6f8fa",
      "--ink-hover": "#eaeef2",
      "--paper": "#1f2328",
      "--paper-dim": "#59636e",
      "--paper-faint": "#6a7480",
      "--brass": "#0969da",
      "--brass-ink": "#ffffff",
      "--sage": "#1a7f37",
      "--danger": "#cf222e",
      "--danger-strong": "#cf222e",
      "--danger-contrast": "#ffffff",
      "--warning": "#9a6700",
      "--chrome-bg": "#f6f8fa",
      "--chrome-bg-deep": "#eef1f4",
      "--icon-tile": "#ffffff",
      "--scrim": "rgb(31 35 40 / 0.4)",
      "--shadow-rgb": "31 35 40",
      "--chart-messages": "#0969da",
      "--chart-memory": "#6e7781",
      "--chart-system": "#9a6700",
      "--chart-tools": "#bc4c00",
      "--chart-buffer": "#d0d7de",
      "--role-user": "#0969da",
      "--chrome-bg-rgb": hexToRgb("#f6f8fa"),
      "--chrome-bg-deep-rgb": hexToRgb("#eef1f4"),
      "--sans": sansStack,
      "--serif": sansStack,
    }),
    dark: withRgbCompanions({
      "--ink": "#0d1117",
      "--ink-panel": "#161b22",
      "--ink-raised": "#1c2128",
      "--ink-hover": "#262c36",
      "--paper": "#e6edf3",
      "--paper-dim": "#9198a1",
      "--paper-faint": "#8b949e",
      "--brass": "#58a6ff",
      "--brass-ink": "#0d1117",
      "--sage": "#3fb950",
      "--danger": "#f85149",
      "--danger-strong": "#da3633",
      "--danger-contrast": "#ffffff",
      "--warning": "#d29922",
      "--chrome-bg": "#010409",
      "--chrome-bg-deep": "#0d1117",
      "--icon-tile": "#f0f6fc",
      "--scrim": "rgb(1 4 9 / 0.7)",
      "--shadow-rgb": "1 4 9",
      "--chart-messages": "#4493f8",
      "--chart-memory": "#7d8590",
      "--chart-system": "#d29922",
      "--chart-tools": "#db6d28",
      "--chart-buffer": "#30363d",
      "--role-user": "#79c0ff",
      "--chrome-bg-rgb": hexToRgb("#010409"),
      "--chrome-bg-deep-rgb": hexToRgb("#0d1117"),
      "--sans": sansStack,
      "--serif": sansStack,
    }),
  },
  {
    id: "terminal",
    name: "Terminal",
    light: withRgbCompanions({
      "--ink": "#f4f4ec",
      "--ink-panel": "#fbfbf4",
      "--ink-raised": "#e9e9df",
      "--ink-hover": "#deded2",
      "--paper": "#101410",
      "--paper-dim": "#3f4a3f",
      "--paper-faint": "#5c665c",
      "--brass": "#0f7a3d",
      "--brass-ink": "#f4f4ec",
      "--sage": "#0f7a3d",
      "--danger": "#b3202c",
      "--danger-strong": "#b3202c",
      "--danger-contrast": "#ffffff",
      "--warning": "#8a5a00",
      "--chrome-bg": "#e9e9df",
      "--chrome-bg-deep": "#deded2",
      "--icon-tile": "#ffffff",
      "--scrim": "rgb(16 20 16 / 0.35)",
      "--shadow-rgb": "16 20 16",
      "--chart-messages": "#0f5fa8",
      "--chart-memory": "#6b756b",
      "--chart-system": "#8a5a00",
      "--chart-tools": "#a84f00",
      "--chart-buffer": "#c9c9ba",
      "--role-user": "#0f5fa8",
      "--chrome-bg-rgb": hexToRgb("#e9e9df"),
      "--chrome-bg-deep-rgb": hexToRgb("#deded2"),
      "--sans": terminalStack,
      "--serif": terminalStack,
      "--mono": terminalStack,
      "--radius-xs": "2px",
      "--radius-sm": "3px",
      "--radius-md": "4px",
      "--radius-lg": "4px",
      "--radius-xl": "6px",
      "--radius-2xl": "8px",
      "--radius-pill": "4px",
    }),
    dark: withRgbCompanions({
      "--ink": "#0c0f0c",
      "--ink-panel": "#111511",
      "--ink-raised": "#181d18",
      "--ink-hover": "#222822",
      "--paper": "#d8e8d8",
      "--paper-dim": "#93a893",
      "--paper-faint": "#8a9a8a",
      "--brass": "#4ade80",
      "--brass-ink": "#08120a",
      "--sage": "#4ade80",
      "--danger": "#ff6b6b",
      "--danger-strong": "#e03131",
      "--danger-contrast": "#ffffff",
      "--warning": "#e5c07b",
      "--chrome-bg": "#080b08",
      "--chrome-bg-deep": "#0c0f0c",
      "--icon-tile": "#e8f5e9",
      "--scrim": "rgb(0 0 0 / 0.7)",
      "--shadow-rgb": "0 0 0",
      "--chart-messages": "#61afef",
      "--chart-memory": "#7f8b7f",
      "--chart-system": "#e5c07b",
      "--chart-tools": "#e08a4a",
      "--chart-buffer": "#2a312a",
      "--role-user": "#61afef",
      "--chrome-bg-rgb": hexToRgb("#080b08"),
      "--chrome-bg-deep-rgb": hexToRgb("#0c0f0c"),
      "--sans": terminalStack,
      "--serif": terminalStack,
      "--mono": terminalStack,
      "--radius-xs": "2px",
      "--radius-sm": "3px",
      "--radius-md": "4px",
      "--radius-lg": "4px",
      "--radius-xl": "6px",
      "--radius-2xl": "8px",
      "--radius-pill": "4px",
    }),
  },
  {
    id: "meadow",
    name: "Meadow",
    light: withRgbCompanions({
      "--ink": "#fbfaf3",
      "--ink-panel": "#ffffff",
      "--ink-raised": "#f2f3e7",
      "--ink-hover": "#e7e9d9",
      "--paper": "#2c3327",
      "--paper-dim": "#5f6856",
      "--paper-faint": "#6a7360",
      "--brass": "#5f7a3c",
      "--brass-ink": "#ffffff",
      "--sage": "#587339",
      "--danger": "#a8503a",
      "--danger-strong": "#b0573f",
      "--danger-contrast": "#ffffff",
      "--warning": "#8a6a1f",
      "--chrome-bg": "#f3f2e6",
      "--chrome-bg-deep": "#e9e8d8",
      "--icon-tile": "#ffffff",
      "--scrim": "rgb(44 51 39 / 0.35)",
      "--shadow-rgb": "44 51 39",
      "--chart-messages": "#3f7a8c",
      "--chart-memory": "#7f8772",
      "--chart-system": "#8a6a1f",
      "--chart-tools": "#b06a3a",
      "--chart-buffer": "#dadbca",
      "--role-user": "#3f7a8c",
      "--chrome-bg-rgb": hexToRgb("#f3f2e6"),
      "--chrome-bg-deep-rgb": hexToRgb("#e9e8d8"),
      "--serif": serifStack,
    }),
    dark: withRgbCompanions({
      "--ink": "#1d211b",
      "--ink-panel": "#22261f",
      "--ink-raised": "#2a2f26",
      "--ink-hover": "#33392e",
      "--paper": "#e9ecdf",
      "--paper-dim": "#b0b6a3",
      "--paper-faint": "#98a08c",
      "--brass": "#a8c47a",
      "--brass-ink": "#1d211b",
      "--sage": "#a8c47a",
      "--danger": "#d9907a",
      "--danger-strong": "#c2603f",
      "--danger-contrast": "#ffffff",
      "--warning": "#d6bd7a",
      "--chrome-bg": "#181c16",
      "--chrome-bg-deep": "#1d211b",
      "--icon-tile": "#eef3e4",
      "--scrim": "rgb(0 0 0 / 0.55)",
      "--shadow-rgb": "0 0 0",
      "--chart-messages": "#8fb8c9",
      "--chart-memory": "#9aa391",
      "--chart-system": "#d6bd7a",
      "--chart-tools": "#d99a6c",
      "--chart-buffer": "#3a4034",
      "--role-user": "#8fb8c9",
      "--chrome-bg-rgb": hexToRgb("#181c16"),
      "--chrome-bg-deep-rgb": hexToRgb("#1d211b"),
      "--serif": serifStack,
    }),
  },
  {
    id: "ocean",
    name: "Ocean",
    light: withRgbCompanions({
      "--ink": "#f7fafc",
      "--ink-panel": "#ffffff",
      "--ink-raised": "#eef3f8",
      "--ink-hover": "#e2eaf2",
      "--paper": "#12293a",
      "--paper-dim": "#4c6475",
      "--paper-faint": "#5a7383",
      "--brass": "#0f6c8c",
      "--brass-ink": "#ffffff",
      "--sage": "#2f7d6d",
      "--danger": "#b3443c",
      "--danger-strong": "#b3443c",
      "--danger-contrast": "#ffffff",
      "--warning": "#8a6314",
      "--chrome-bg": "#eef4f9",
      "--chrome-bg-deep": "#e3ecf4",
      "--icon-tile": "#ffffff",
      "--scrim": "rgb(18 41 58 / 0.35)",
      "--shadow-rgb": "18 41 58",
      "--chart-messages": "#2b7bbf",
      "--chart-memory": "#7a8b97",
      "--chart-system": "#8a6314",
      "--chart-tools": "#c06a35",
      "--chart-buffer": "#d2dde6",
      "--role-user": "#2b7bbf",
      "--chrome-bg-rgb": hexToRgb("#eef4f9"),
      "--chrome-bg-deep-rgb": hexToRgb("#e3ecf4"),
      "--sans": sansStack,
      "--serif": sansStack,
    }),
    dark: withRgbCompanions({
      "--ink": "#0d1b26",
      "--ink-panel": "#122433",
      "--ink-raised": "#172c3d",
      "--ink-hover": "#1f394d",
      "--paper": "#e2eef6",
      "--paper-dim": "#9fb6c7",
      "--paper-faint": "#6f889a",
      "--brass": "#4fb3d9",
      "--brass-ink": "#0d1b26",
      "--sage": "#57c2ad",
      "--danger": "#f08a7e",
      "--danger-strong": "#d05a4a",
      "--danger-contrast": "#ffffff",
      "--warning": "#e0c173",
      "--chrome-bg": "#0a1620",
      "--chrome-bg-deep": "#0d1b26",
      "--icon-tile": "#e6f4fb",
      "--scrim": "rgb(0 0 0 / 0.6)",
      "--shadow-rgb": "0 0 0",
      "--chart-messages": "#5aa9e6",
      "--chart-memory": "#8199a8",
      "--chart-system": "#e0c173",
      "--chart-tools": "#e59a6a",
      "--chart-buffer": "#22384a",
      "--role-user": "#8fcbf0",
      "--chrome-bg-rgb": hexToRgb("#0a1620"),
      "--chrome-bg-deep-rgb": hexToRgb("#0d1b26"),
      "--sans": sansStack,
      "--serif": sansStack,
    }),
  },
  {
    id: "sepia",
    name: "Sepia",
    light: withRgbCompanions({
      "--ink": "#f6efe0",
      "--ink-panel": "#fbf6ea",
      "--ink-raised": "#efe5d2",
      "--ink-hover": "#e5d9c2",
      "--paper": "#3b2f22",
      "--paper-dim": "#6d5c47",
      "--paper-faint": "#7a6a55",
      "--brass": "#8a5a2b",
      "--brass-ink": "#fff8ec",
      "--sage": "#6d7040",
      "--danger": "#a4432c",
      "--danger-strong": "#a4432c",
      "--danger-contrast": "#ffffff",
      "--warning": "#8a6314",
      "--chrome-bg": "#f1e8d6",
      "--chrome-bg-deep": "#e7dcc6",
      "--icon-tile": "#fffaf0",
      "--scrim": "rgb(59 47 34 / 0.35)",
      "--shadow-rgb": "59 47 34",
      "--chart-messages": "#3f6f9a",
      "--chart-memory": "#8a7a63",
      "--chart-system": "#8a6314",
      "--chart-tools": "#b0642f",
      "--chart-buffer": "#dccfb5",
      "--role-user": "#3f6f9a",
      "--chrome-bg-rgb": hexToRgb("#f1e8d6"),
      "--chrome-bg-deep-rgb": hexToRgb("#e7dcc6"),
      "--serif": serifStack,
    }),
    dark: withRgbCompanions({
      "--ink": "#211b14",
      "--ink-panel": "#272017",
      "--ink-raised": "#30281d",
      "--ink-hover": "#3b3124",
      "--paper": "#eadfc9",
      "--paper-dim": "#b8a88d",
      "--paper-faint": "#9d8d77",
      "--brass": "#d8a86a",
      "--brass-ink": "#211b14",
      "--sage": "#a8ab7a",
      "--danger": "#d9947a",
      "--danger-strong": "#c2603f",
      "--danger-contrast": "#ffffff",
      "--warning": "#d6bd7a",
      "--chrome-bg": "#1b1610",
      "--chrome-bg-deep": "#211b14",
      "--icon-tile": "#f3e9d4",
      "--scrim": "rgb(0 0 0 / 0.55)",
      "--shadow-rgb": "0 0 0",
      "--chart-messages": "#8fb3d1",
      "--chart-memory": "#a2927a",
      "--chart-system": "#d6bd7a",
      "--chart-tools": "#d99a6c",
      "--chart-buffer": "#403528",
      "--role-user": "#8fb3d1",
      "--chrome-bg-rgb": hexToRgb("#1b1610"),
      "--chrome-bg-deep-rgb": hexToRgb("#211b14"),
      "--serif": serifStack,
    }),
  },
];

export function skinById(id: string): SkinDefinition | undefined {
  return skins.find((skin) => skin.id === id);
}

/** The tokens one skin paints with in one resolved mode. */
export function skinTokens(id: string, mode: ResolvedMode): Record<string, string> {
  const skin = skinById(id) ?? skins[0];
  return mode === "light" ? skin.light : skin.dark;
}

/**
 * Custom skins available to the applier.
 *
 * A module-level registry rather than context state because `applyAppearance`
 * also runs before React mounts, from the first-paint cache in `main.tsx`.
 */
let customSkins: CustomSkin[] = [];

export function setCustomSkins(list: CustomSkin[]): void {
  customSkins = list;
}

/** Cache the choice, including the active custom skin's definition. */
function cacheActive(mode: SkinMode, skinId: string): void {
  writeCachedAppearance({ mode, skin: skinId, custom: customSkinById(skinId) });
}

export function customSkinById(id: string): CustomSkin | undefined {
  return customSkins.find((skin) => skin.id === id);
}

/** The palette a custom skin paints with: its base, with its own overrides. */
export function customSkinTokens(
  skin: CustomSkin,
  mode: ResolvedMode,
): Record<string, string> {
  const base = skinById(skin.base) ?? skins[0];
  const baseTokens = mode === "light" ? base.light : base.dark;
  const overrides = skin.modes[mode].tokens;
  return withRgbCompanions({ ...baseTokens, ...overrides });
}

const radiusPresets: Record<RadiusId, Record<string, string>> = {
  sharp: {
    "--radius-xs": "2px",
    "--radius-sm": "3px",
    "--radius-md": "4px",
    "--radius-lg": "5px",
    "--radius-xl": "6px",
    "--radius-2xl": "8px",
  },
  soft: {
    "--radius-xs": "4px",
    "--radius-sm": "6px",
    "--radius-md": "8px",
    "--radius-lg": "10px",
    "--radius-xl": "14px",
    "--radius-2xl": "16px",
  },
  round: {
    "--radius-xs": "6px",
    "--radius-sm": "9px",
    "--radius-md": "12px",
    "--radius-lg": "16px",
    "--radius-xl": "20px",
    "--radius-2xl": "24px",
  },
};

const fontStacks: Record<FontId, string> = {
  "system-sans": sansStack,
  "system-serif": serifStack,
  "system-mono": terminalStack,
};

/**
 * Extra tokens a custom skin contributes beyond its palette: fonts, corner
 * shape, and the page background.
 */
function customSkinExtras(skin: CustomSkin): Record<string, string> {
  const extras: Record<string, string> = {};
  if (skin.font) extras["--sans"] = fontStacks[skin.font];
  if (skin.mono) extras["--mono"] = fontStacks[skin.mono];
  if (skin.radius) Object.assign(extras, radiusPresets[skin.radius]);
  const background = skin.background;
  if (!background || background.kind === "none") return extras;
  if (background.color) {
    extras["--page-bg"] = background.color;
  }
  if (background.kind === "texture" && background.texture) {
    extras["--bg-texture"] = textureLayer(
      background.texture,
      "rgb(var(--paper-rgb) / 0.05)",
    );
    if (background.texture === "dots") {
      extras["--bg-texture-size"] = "18px 18px";
    } else if (background.texture === "grid") {
      extras["--bg-texture-size"] = "24px 24px";
    }
  }
  if (background.kind === "image" && background.image) {
    extras["--bg-image"] = `url("${background.image}")`;
  }
  extras["--surface-alpha"] = String(Math.max(0.15, 1 - background.overlay));
  return extras;
}

/** Tokens the appearance layer may write. Anything else is ignored. */
const tokenPrefixes = ["--", "--chrome-"];

const appliedKeys = new Set<string>();

function clearApplied(root: HTMLElement) {
  for (const key of appliedKeys) root.style.removeProperty(key);
  appliedKeys.clear();
}

/**
 * Apply a skin and mode to the document.
 *
 * Idempotent: calling it again with the same values rewrites the same keys, so
 * React StrictMode's double effect is harmless. A custom skin whose id is not
 * in the registry falls back to the built-in base it names, or to CowBot.
 */
export function applyAppearance(skinId: string, mode: ResolvedMode): void {
  const root = document.documentElement;
  clearApplied(root);
  const custom = customSkinById(skinId);
  const builtin = skinById(skinId);
  let tokens: Record<string, string>;
  if (custom) {
    tokens = { ...customSkinTokens(custom, mode), ...customSkinExtras(custom) };
    // A texture or image without an explicit page color sits on the skin's own
    // page color, not on a transparent body.
    if (
      custom.background &&
      custom.background.kind !== "none" &&
      !custom.background.color
    ) {
      tokens["--page-bg"] = tokens["--ink"];
    }
  } else {
    const skin = builtin ?? skins[0];
    tokens = mode === "light" ? skin.light : skin.dark;
  }
  for (const [key, value] of Object.entries(tokens)) {
    if (!tokenPrefixes.some((prefix) => key.startsWith(prefix))) continue;
    root.style.setProperty(key, value);
    appliedKeys.add(key);
  }
  root.dataset.skin = custom ? custom.id : (builtin ?? skins[0]).id;
  root.dataset.mode = mode;
  if (custom && custom.background && custom.background.kind !== "none") {
    root.dataset.hasBackground = "true";
  } else {
    delete root.dataset.hasBackground;
  }
  root.style.colorScheme = mode;
}

export interface CachedAppearance {
  mode: SkinMode;
  skin: string;
  /** The active custom skin's definition, so the first paint can draw it. */
  custom?: CustomSkin;
}

export function readCachedAppearance(): CachedAppearance {
  try {
    const raw = window.localStorage.getItem(CACHE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<CachedAppearance>;
      const mode =
        parsed.mode === "light" || parsed.mode === "dark" || parsed.mode === "system"
          ? parsed.mode
          : "system";
      const custom =
        parsed.custom && typeof parsed.custom === "object"
          ? (parsed.custom as CustomSkin)
          : undefined;
      return {
        mode,
        skin: typeof parsed.skin === "string" ? parsed.skin : "cowbot",
        custom,
      };
    }
  } catch {
    // A read-only WebView storage must not stop the app from starting.
  }
  return { mode: "system", skin: "cowbot" };
}

export function writeCachedAppearance(value: CachedAppearance): void {
  try {
    // A background image can be large; the cache only needs enough to paint the
    // first frame, so a cached custom skin drops it.
    const custom = value.custom
      ? {
          ...value.custom,
          background: value.custom.background
            ? { ...value.custom.background, image: null }
            : null,
        }
      : undefined;
    window.localStorage.setItem(CACHE_KEY, JSON.stringify({ ...value, custom }));
  } catch {
    // Ignore: the cache is an optimisation, not the source of truth.
  }
}

function prefersDark(): boolean {
  return window.matchMedia("(prefers-color-scheme: dark)").matches;
}

export function resolveMode(mode: SkinMode, systemDark: boolean): ResolvedMode {
  if (mode === "light" || mode === "dark") return mode;
  return systemDark ? "dark" : "light";
}

export interface AppearanceValue {
  mode: SkinMode;
  resolvedMode: ResolvedMode;
  activeSkin: string;
  customSkins: CustomSkin[];
  setMode: (mode: SkinMode) => Promise<void>;
  setActiveSkin: (id: string) => Promise<void>;
  saveCustomSkin: (skin: CustomSkin) => Promise<void>;
  deleteCustomSkin: (id: string) => Promise<void>;
  importSkinFile: (path: string) => Promise<CustomSkin>;
  importSkinText: (text: string) => Promise<CustomSkin>;
  exportSkinFile: (id: string, path: string) => Promise<void>;
}

const AppearanceContext = createContext<AppearanceValue | null>(null);

export function AppearanceProvider({ children }: { children: ReactNode }) {
  const [mode, setModeState] = useState<SkinMode>(() => readCachedAppearance().mode);
  const [activeSkin, setActiveSkinState] = useState<string>(
    () => readCachedAppearance().skin,
  );
  const [custom, setCustom] = useState<CustomSkin[]>([]);
  const [systemDark, setSystemDark] = useState<boolean>(prefersDark);
  const changedLocally = useRef(false);

  const resolvedMode = resolveMode(mode, systemDark);

  useEffect(() => {
    setCustomSkins(custom);
    applyAppearance(activeSkin, resolvedMode);
  }, [activeSkin, resolvedMode, custom]);

  useEffect(() => {
    const query = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = (event: MediaQueryListEvent) => setSystemDark(event.matches);
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
  }, []);

  useEffect(() => {
    let cancelled = false;
    getAppearance()
      .then((stored: AppearanceView) => {
        if (cancelled) return;
        setCustom(stored.custom_skins);
        setCustomSkins(stored.custom_skins);
        if (changedLocally.current) return;
        setModeState(stored.mode);
        setActiveSkinState(stored.active_skin);
        writeCachedAppearance({ mode: stored.mode, skin: stored.active_skin });
      })
      .catch(() => {
        // The cached choice keeps working when the backend cannot answer.
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const setMode = useCallback(async (next: SkinMode) => {
    changedLocally.current = true;
    setModeState(next);
    cacheActive(next, readCachedAppearance().skin);
    await setAppearanceMode(next);
  }, []);

  const setActiveSkin = useCallback(async (id: string) => {
    changedLocally.current = true;
    setActiveSkinState(id);
    cacheActive(readCachedAppearance().mode, id);
    await persistActiveSkin(id);
  }, []);

  /** Replace the registry and the list in one step. */
  const rememberSkin = useCallback((next: CustomSkin[]) => {
    setCustom(next);
    setCustomSkins(next);
    return next;
  }, []);

  const activate = useCallback(
    async (list: CustomSkin[], id: string) => {
      changedLocally.current = true;
      setActiveSkinState(id);
      writeCachedAppearance({
        mode: readCachedAppearance().mode,
        skin: id,
        custom: list.find((skin) => skin.id === id),
      });
      await persistActiveSkin(id);
    },
    [],
  );

  const saveCustomSkin = useCallback(
    async (skin: CustomSkin) => {
      await upsertCustomSkin(skin);
      const next = rememberSkin(
        custom.some((existing) => existing.id === skin.id)
          ? custom.map((existing) => (existing.id === skin.id ? skin : existing))
          : [...custom, skin],
      );
      // A saved skin is usually the one the user wants to see.
      await activate(next, skin.id);
    },
    [custom, rememberSkin, activate],
  );

  const deleteCustomSkin = useCallback(
    async (id: string) => {
      await removeCustomSkin(id);
      const next = rememberSkin(custom.filter((skin) => skin.id !== id));
      if (activeSkin === id) {
        await activate(next, "cowbot");
      }
    },
    [custom, activeSkin, rememberSkin, activate],
  );

  const importSkinFile = useCallback(
    async (path: string) => {
      const skin = await importSkin(path);
      const next = rememberSkin(
        custom.some((existing) => existing.id === skin.id)
          ? custom.map((existing) => (existing.id === skin.id ? skin : existing))
          : [...custom, skin],
      );
      await activate(next, skin.id);
      return skin;
    },
    [custom, rememberSkin, activate],
  );

  const importSkinText = useCallback(
    async (text: string) => {
      const skin = await parseSkinText(text);
      await upsertCustomSkin(skin);
      const next = rememberSkin(
        custom.some((existing) => existing.id === skin.id)
          ? custom.map((existing) => (existing.id === skin.id ? skin : existing))
          : [...custom, skin],
      );
      await activate(next, skin.id);
      return skin;
    },
    [custom, rememberSkin, activate],
  );

  const exportSkinFile = useCallback(async (id: string, path: string) => {
    await exportSkin(id, path);
  }, []);

  const value = useMemo<AppearanceValue>(
    () => ({
      mode,
      resolvedMode,
      activeSkin,
      customSkins: custom,
      setMode,
      setActiveSkin,
      saveCustomSkin,
      deleteCustomSkin,
      importSkinFile,
      importSkinText,
      exportSkinFile,
    }),
    [
      mode,
      resolvedMode,
      activeSkin,
      custom,
      setMode,
      setActiveSkin,
      saveCustomSkin,
      deleteCustomSkin,
      importSkinFile,
      importSkinText,
      exportSkinFile,
    ],
  );

  return (
    <AppearanceContext.Provider value={value}>{children}</AppearanceContext.Provider>
  );
}

export function useAppearance(): AppearanceValue {
  const value = useContext(AppearanceContext);
  if (!value) {
    throw new Error("useAppearance must be used inside AppearanceProvider");
  }
  return value;
}
