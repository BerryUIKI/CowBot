import type { SkinMode } from "./types";

/**
 * Custom skins: types, validation, and the small conversions the editor needs.
 *
 * The rules here mirror `desktop/src-tauri/src/skins.rs`, which is the copy that
 * guards the app from a shared `.cowskin` file. This copy exists so the editor
 * can explain a problem before anything is written.
 */

export const BUILTIN_SKIN_IDS = [
  "cowbot",
  "mono",
  "terminal",
  "meadow",
  "ocean",
  "sepia",
] as const;

export type BuiltinSkinId = (typeof BUILTIN_SKIN_IDS)[number];

/** Color tokens a custom skin may set; derived tokens follow them. */
export const COLOR_TOKENS = [
  "--ink",
  "--ink-panel",
  "--ink-raised",
  "--ink-hover",
  "--paper",
  "--paper-dim",
  "--paper-faint",
  "--brass",
  "--brass-ink",
  "--sage",
  "--danger",
  "--danger-strong",
  "--danger-contrast",
  "--warning",
  "--chrome-bg",
  "--chrome-bg-deep",
  "--icon-tile",
  "--chart-messages",
  "--chart-memory",
  "--chart-system",
  "--chart-tools",
  "--chart-buffer",
  "--role-user",
] as const;

/** The tokens the editor shows, grouped by what they paint. */
export const EDITOR_GROUPS: { titleKey: string; tokens: string[] }[] = [
  {
    titleKey: "settings.appearance.groupSurfaces",
    tokens: ["--ink", "--ink-panel", "--ink-raised", "--ink-hover", "--chrome-bg", "--chrome-bg-deep"],
  },
  {
    titleKey: "settings.appearance.groupText",
    tokens: ["--paper", "--paper-dim", "--paper-faint"],
  },
  {
    titleKey: "settings.appearance.groupAccents",
    tokens: ["--brass", "--brass-ink", "--sage", "--danger", "--warning"],
  },
];

export const FONT_IDS = ["system-sans", "system-serif", "system-mono"] as const;
export const RADIUS_IDS = ["sharp", "soft", "round"] as const;
export const BACKGROUND_KINDS = ["none", "color", "texture", "image"] as const;
export const TEXTURE_IDS = ["none", "dots", "grid", "grain"] as const;

export type FontId = (typeof FONT_IDS)[number];
export type RadiusId = (typeof RADIUS_IDS)[number];
export type BackgroundKind = (typeof BACKGROUND_KINDS)[number];
export type TextureId = (typeof TEXTURE_IDS)[number];

export interface SkinBackground {
  kind: BackgroundKind;
  color?: string | null;
  texture?: TextureId | null;
  image?: string | null;
  /** How far the background shows through, 0 (hidden) to 1. */
  overlay: number;
}

export interface SkinPalette {
  tokens: Record<string, string>;
}

export interface CustomSkin {
  id: string;
  name: string;
  base: BuiltinSkinId;
  modes: { light: SkinPalette; dark: SkinPalette };
  /** UI font. `system-serif` uses the skin's serif stack for body text. */
  font?: FontId | null;
  /** Code font. */
  mono?: FontId | null;
  radius?: RadiusId | null;
  background?: SkinBackground | null;
}

/** Largest image accepted, in data-URL characters (about 2 MB decoded). */
export const MAX_IMAGE_CHARS = 2_800_000;
export const MAX_SKINS = 20;
export const MAX_NAME_CHARS = 48;

const HEX = /^#[0-9a-fA-F]{6}$/;
const IMAGE_PREFIXES = [
  "data:image/png;base64,",
  "data:image/jpeg;base64,",
  "data:image/webp;base64,",
];

export function isHexColor(value: string): boolean {
  return HEX.test(value);
}

/** A page paint: a hex color, `transparent`, or a bounded `rgb(r g b / a)`. */
export function isPaintColor(value: string): boolean {
  if (HEX.test(value) || value === "transparent") return true;
  const match = /^rgb\(\s*(\d{1,3})\s+(\d{1,3})\s+(\d{1,3})\s*\/\s*([0-9.]+)\s*\)$/.exec(value);
  if (!match) return false;
  const channels = match.slice(1, 4).every((part) => Number(part) <= 255);
  const alpha = Number(match[4]);
  return channels && Number.isFinite(alpha) && alpha >= 0 && alpha <= 1;
}

export function isImageDataUrl(value: string): boolean {
  const prefix = IMAGE_PREFIXES.find((candidate) => value.startsWith(candidate));
  if (!prefix) return false;
  if (value.length > MAX_IMAGE_CHARS) return false;
  return /^[A-Za-z0-9+/=]+$/.test(value.slice(prefix.length));
}

/**
 * Check a skin and return the first problem, or `null`.
 *
 * Returns a translation key plus the offending token so the caller can render a
 * localized message instead of the backend's English one.
 */
export function validateSkin(skin: CustomSkin): { key: string; token?: string } | null {
  if (!/^custom-[a-z0-9-]{2,58}$/.test(skin.id)) {
    return { key: "settings.appearance.errorId" };
  }
  const name = skin.name.trim();
  if (!name || name.length > MAX_NAME_CHARS) {
    return { key: "settings.appearance.errorName" };
  }
  if (!BUILTIN_SKIN_IDS.includes(skin.base)) {
    return { key: "settings.appearance.errorBase" };
  }
  if (skin.font && !FONT_IDS.includes(skin.font)) {
    return { key: "settings.appearance.errorFont" };
  }
  if (skin.mono && !FONT_IDS.includes(skin.mono)) {
    return { key: "settings.appearance.errorFont" };
  }
  if (skin.radius && !RADIUS_IDS.includes(skin.radius)) {
    return { key: "settings.appearance.errorRadius" };
  }
  for (const mode of ["light", "dark"] as const) {
    for (const [token, value] of Object.entries(skin.modes[mode].tokens)) {
      if (!(COLOR_TOKENS as readonly string[]).includes(token)) {
        return { key: "settings.appearance.errorToken", token };
      }
      if (!isHexColor(value)) {
        return { key: "settings.appearance.errorColor", token };
      }
    }
  }
  const background = skin.background;
  if (background) {
    if (!BACKGROUND_KINDS.includes(background.kind)) {
      return { key: "settings.appearance.errorBackground" };
    }
    if (!(background.overlay >= 0 && background.overlay <= 1)) {
      return { key: "settings.appearance.errorOverlay" };
    }
    if (background.color && !isPaintColor(background.color)) {
      return { key: "settings.appearance.errorColor", token: "--ink" };
    }
    if (background.texture && !TEXTURE_IDS.includes(background.texture)) {
      return { key: "settings.appearance.errorBackground" };
    }
    if (background.kind === "color" && !background.color) {
      return { key: "settings.appearance.errorBackground" };
    }
    if (background.kind === "texture" && !background.texture) {
      return { key: "settings.appearance.errorBackground" };
    }
    if (background.kind === "image") {
      if (!background.image || !isImageDataUrl(background.image)) {
        return { key: "settings.appearance.errorImage" };
      }
    }
  }
  return null;
}

/** A fresh id. The backend accepts `custom-` followed by lowercase hex. */
export function newCustomSkinId(): string {
  const random = Math.random().toString(16).slice(2, 10);
  const stamp = Date.now().toString(16).slice(-8);
  return `custom-${stamp}${random}`;
}

export function emptySkin(name = "", base: BuiltinSkinId = "cowbot"): CustomSkin {
  return {
    id: newCustomSkinId(),
    name,
    base,
    modes: { light: { tokens: {} }, dark: { tokens: {} } },
    font: "system-sans",
    mono: "system-mono",
    radius: "soft",
    background: { kind: "none", color: null, texture: null, image: null, overlay: 0 },
  };
}

export function modeLabelKey(mode: SkinMode): string {
  return mode === "light"
    ? "settings.appearance.modeLight"
    : mode === "dark"
      ? "settings.appearance.modeDark"
      : "settings.appearance.modeSystem";
}

/**
 * Downscale and re-encode a picture in the browser.
 *
 * The Rust side never decodes an image, and the stored value has to stay under
 * the size cap, so the browser does the work: scale the longest edge to
 * `MAX_EDGE`, then lower the quality until the data URL fits.
 */
export const MAX_IMAGE_EDGE = 2560;

export async function backgroundToDataUrl(file: File): Promise<string> {
  const bitmap = await createImageBitmap(file);
  try {
    const scale = Math.min(1, MAX_IMAGE_EDGE / Math.max(bitmap.width, bitmap.height));
    const width = Math.max(1, Math.round(bitmap.width * scale));
    const height = Math.max(1, Math.round(bitmap.height * scale));
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext("2d");
    if (!context) throw new Error("no canvas");
    context.drawImage(bitmap, 0, 0, width, height);
    for (const quality of [0.82, 0.7, 0.58, 0.45]) {
      for (const type of ["image/webp", "image/jpeg"]) {
        const url = canvas.toDataURL(type, quality);
        if (url.startsWith(`data:${type};base64,`) && isImageDataUrl(url)) return url;
      }
    }
    throw new Error("too large");
  } finally {
    bitmap.close();
  }
}

/** A CSS `background-image` layer for the built-in texture presets. */
export function textureLayer(texture: TextureId, color: string): string {
  switch (texture) {
    case "dots":
      return `radial-gradient(${color} 1px, transparent 1px)`;
    case "grid":
      return `linear-gradient(${color} 1px, transparent 1px), linear-gradient(90deg, ${color} 1px, transparent 1px)`;
    case "grain":
      return `repeating-radial-gradient(circle at 0 0, transparent 0, ${color} 1px, transparent 2px)`;
    default:
      return "none";
  }
}
