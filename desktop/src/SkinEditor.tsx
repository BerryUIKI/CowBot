import { useMemo, useRef, useState } from "react";

import { errorMessage } from "./errors";
import { useI18n } from "./i18n";
import {
  BACKGROUND_KINDS,
  EDITOR_GROUPS,
  FONT_IDS,
  MAX_NAME_CHARS,
  RADIUS_IDS,
  TEXTURE_IDS,
  backgroundToDataUrl,
  emptySkin,
  isPaintColor,
  validateSkin,
  type BackgroundKind,
  type BuiltinSkinId,
  type CustomSkin,
  type FontId,
  type RadiusId,
  type SkinBackground,
  type TextureId,
} from "./customSkin";
import Modal from "./Modal";
import { skinTokens, skins, type ResolvedMode } from "./appearance";
import type { TranslationKey } from "./i18n";

/**
 * Create or edit a custom skin.
 *
 * The editor starts from a built-in skin, so a user only changes what they care
 * about: the rest of the palette keeps the base skin's values. Every mode has
 * its own color set, and the preview on the right follows the edit live.
 */

interface SkinEditorProps {
  /** The skin being edited, or `null` to create one. */
  initial: CustomSkin | null;
  /** The mode the preview starts in. */
  mode: ResolvedMode;
  onCancel: () => void;
  onSave: (skin: CustomSkin) => Promise<void>;
}

const tokenLabels: Record<string, string> = {
  "--ink": "settings.appearance.tokenInk",
  "--ink-panel": "settings.appearance.tokenPanel",
  "--ink-raised": "settings.appearance.tokenRaised",
  "--ink-hover": "settings.appearance.tokenHover",
  "--chrome-bg": "settings.appearance.tokenChrome",
  "--chrome-bg-deep": "settings.appearance.tokenChromeDeep",
  "--paper": "settings.appearance.tokenPaper",
  "--paper-dim": "settings.appearance.tokenPaperDim",
  "--paper-faint": "settings.appearance.tokenPaperFaint",
  "--brass": "settings.appearance.tokenBrass",
  "--brass-ink": "settings.appearance.tokenBrassInk",
  "--sage": "settings.appearance.tokenSage",
  "--danger": "settings.appearance.tokenDanger",
  "--warning": "settings.appearance.tokenWarning",
};

/** Fallback when a base skin does not declare a token the editor shows. */
const fallbackTokens: Record<string, string> = {
  "--ink": "#272622",
  "--ink-panel": "#242320",
  "--ink-raised": "#2e2c27",
  "--ink-hover": "#35322c",
  "--chrome-bg": "#2b2924",
  "--chrome-bg-deep": "#262521",
  "--paper": "#f0eee7",
  "--paper-dim": "#b8b3a7",
  "--paper-faint": "#847f73",
  "--brass": "#c9a66b",
  "--brass-ink": "#24221d",
  "--sage": "#9aa88f",
  "--danger": "#d0907f",
  "--warning": "#d8b679",
};

const paintPresets = [
  { value: "transparent", key: "settings.appearance.paintTransparent" },
  { value: "#1b1a18", key: "settings.appearance.paintInk" },
  { value: "#272622", key: "settings.appearance.paintCharcoal" },
  { value: "#2b2924", key: "settings.appearance.paintStone" },
  { value: "#3b2f22", key: "settings.appearance.paintCoffee" },
  { value: "#12293a", key: "settings.appearance.paintNight" },
  { value: "#f4f4ec", key: "settings.appearance.paintPaper" },
  { value: "#f6efe0", key: "settings.appearance.paintCream" },
  { value: "#eef4f9", key: "settings.appearance.paintMist" },
  { value: "#f3f2e6", key: "settings.appearance.paintSage" },
] as const;

export default function SkinEditor({
  initial,
  mode,
  onCancel,
  onSave,
}: SkinEditorProps) {
  const { t } = useI18n();
  const [skin, setSkin] = useState<CustomSkin>(() => initial ?? emptySkin());
  const [previewMode, setPreviewMode] = useState<ResolvedMode>(mode);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [imageBusy, setImageBusy] = useState(false);
  const imageInput = useRef<HTMLInputElement | null>(null);

  const isNew = initial === null;

  function patch(next: Partial<CustomSkin>) {
    setSkin((current) => ({ ...current, ...next }));
  }

  function patchBackground(next: Partial<SkinBackground>) {
    setSkin((current) => {
      const merged: SkinBackground = {
        kind: "none",
        color: null,
        texture: null,
        image: null,
        overlay: 0,
        ...current.background,
        ...next,
      };
      // Switching the kind fills in the field that kind needs, so a saved skin
      // is never half-configured; the user can still change it afterwards.
      if (merged.kind === "texture" && !merged.texture) merged.texture = "dots";
      if (merged.kind === "color" && !merged.color) merged.color = "#1b1a18";
      if (merged.kind === "image" && !merged.image) merged.kind = "color";
      return { ...current, background: merged };
    });
  }

  function setToken(modeKey: ResolvedMode, token: string, value: string) {
    setSkin((current) => {
      const tokens = { ...current.modes[modeKey].tokens };
      const base = skinTokens(current.base, modeKey)[token] ?? fallbackTokens[token];
      if (value === base) delete tokens[token];
      else tokens[token] = value;
      return {
        ...current,
        modes: { ...current.modes, [modeKey]: { tokens } },
      };
    });
  }

  const previewTokens = useMemo(() => {
    const base = skinTokens(skin.base, previewMode);
    return { ...base, ...skin.modes[previewMode].tokens };
  }, [skin.base, skin.modes, previewMode]);

  const background = skin.background ?? null;
  const previewStyle = {
    "--preview-bg": previewTokens["--ink"] ?? "#272622",
    "--preview-panel": previewTokens["--ink-panel"] ?? "#242320",
    "--preview-raised": previewTokens["--ink-raised"] ?? "#2e2c27",
    "--preview-text": previewTokens["--paper"] ?? "#f0eee7",
    "--preview-dim": previewTokens["--paper-dim"] ?? "#b8b3a7",
    "--preview-accent": previewTokens["--brass"] ?? "#c9a66b",
    "--preview-accent-ink": previewTokens["--brass-ink"] ?? "#24221d",
    "--preview-sidebar": previewTokens["--chrome-bg"] ?? "#2b2924",
    "--preview-radius": previewTokens["--radius-md"] ?? "8px",
    "--preview-page":
      background && background.kind !== "none" && background.color
        ? background.color
        : "transparent",
    "--preview-image":
      background?.kind === "image" && background.image
        ? `url("${background.image}")`
        : "none",
  } as React.CSSProperties;

  async function pickImage(file: File | undefined) {
    if (!file) return;
    setImageBusy(true);
    setError(null);
    try {
      const image = await backgroundToDataUrl(file);
      patchBackground({ kind: "image", image });
    } catch {
      setError(t("settings.appearance.errorImage"));
    } finally {
      setImageBusy(false);
    }
  }

  async function save() {
    setError(null);
    const problem = validateSkin(skin);
    if (problem) {
      setError(
        t(problem.key as TranslationKey, {
          token: problem.token ? t(tokenLabels[problem.token] as TranslationKey) : "",
        }),
      );
      return;
    }
    setBusy(true);
    try {
      await onSave({ ...skin, name: skin.name.trim() });
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal
      title={isNew ? t("settings.appearance.createTitle") : t("settings.appearance.editTitle")}
      onClose={onCancel}
      className="skin-editor-modal"
      footer={
        <>
          <button type="button" className="ghost-button" onClick={onCancel}>
            {t("app.dialog.cancel")}
          </button>
          <button
            type="button"
            className="primary-button"
            onClick={() => void save()}
            disabled={busy}
          >
            {busy ? t("app.dialog.saving") : t("app.dialog.save")}
          </button>
        </>
      }
    >
      <div className="skin-editor">
        <div className="skin-editor-form">
          <label className="field">
            <span className="field-label">{t("settings.appearance.nameLabel")}</span>
            <input
              type="text"
              value={skin.name}
              maxLength={MAX_NAME_CHARS}
              placeholder={t("settings.appearance.namePlaceholder")}
              onChange={(event) => patch({ name: event.target.value })}
            />
          </label>

          <label className="field">
            <span className="field-label">{t("settings.appearance.baseLabel")}</span>
            <select
              value={skin.base}
              onChange={(event) => patch({ base: event.target.value as BuiltinSkinId })}
            >
              {skins.map((option) => (
                <option key={option.id} value={option.id}>
                  {option.name}
                </option>
              ))}
            </select>
          </label>

          <div className="field">
            <span className="field-label">{t("settings.appearance.paletteLabel")}</span>
            <div className="mode-switch" role="tablist" aria-label={t("settings.appearance.paletteLabel")}>
              {(["light", "dark"] as const).map((option) => (
                <button
                  key={option}
                  type="button"
                  role="tab"
                  aria-selected={previewMode === option}
                  className={`mode-switch-option${previewMode === option ? " is-active" : ""}`}
                  onClick={() => setPreviewMode(option)}
                >
                  {option === "light"
                    ? t("settings.appearance.modeLight")
                    : t("settings.appearance.modeDark")}
                </button>
              ))}
            </div>
            {EDITOR_GROUPS.map((group) => (
              <div key={group.titleKey} className="skin-editor-group">
                <span className="skin-editor-group-title">
                  {t(group.titleKey as TranslationKey)}
                </span>
                {group.tokens.map((token) => {
                  const value =
                    skin.modes[previewMode].tokens[token] ??
                    skinTokens(skin.base, previewMode)[token] ??
                    fallbackTokens[token] ??
                    "#000000";
                  return (
                    <label key={token} className="skin-color-row">
                      <span className="skin-color-label">
                        {tokenLabels[token]
                          ? t(tokenLabels[token] as TranslationKey)
                          : token}
                      </span>
                      <input
                        type="color"
                        value={/^#[0-9a-fA-F]{6}$/.test(value) ? value : "#000000"}
                        onChange={(event) =>
                          setToken(previewMode, token, event.target.value)
                        }
                        aria-label={
                          tokenLabels[token]
                            ? t(tokenLabels[token] as TranslationKey)
                            : token
                        }
                      />
                      <span className="skin-color-value">{value}</span>
                    </label>
                  );
                })}
              </div>
            ))}
          </div>

          <label className="field">
            <span className="field-label">{t("settings.appearance.fontLabel")}</span>
            <select
              value={skin.font ?? "system-sans"}
              onChange={(event) => patch({ font: event.target.value as FontId })}
            >
              {FONT_IDS.map((font) => (
                <option key={font} value={font}>
                  {t(`settings.appearance.font.${font}` as TranslationKey)}
                </option>
              ))}
            </select>
          </label>

          <label className="field">
            <span className="field-label">{t("settings.appearance.radiusLabel")}</span>
            <select
              value={skin.radius ?? "soft"}
              onChange={(event) => patch({ radius: event.target.value as RadiusId })}
            >
              {RADIUS_IDS.map((radius) => (
                <option key={radius} value={radius}>
                  {t(`settings.appearance.radius.${radius}` as TranslationKey)}
                </option>
              ))}
            </select>
          </label>

          <div className="field">
            <span className="field-label">{t("settings.appearance.backgroundLabel")}</span>
            <select
              value={background?.kind ?? "none"}
              onChange={(event) =>
                patchBackground({ kind: event.target.value as BackgroundKind })
              }
            >
              {BACKGROUND_KINDS.map((kind) => (
                <option key={kind} value={kind}>
                  {t(`settings.appearance.background.${kind}` as TranslationKey)}
                </option>
              ))}
            </select>
          </div>

          {background && background.kind !== "none" ? (
            <>
              <div className="field">
                <span className="field-label">{t("settings.appearance.paintLabel")}</span>
                <div className="skin-paint-row">
                  {paintPresets.map((preset) => (
                    <button
                      key={preset.value}
                      type="button"
                      className={`skin-swatch${background.color === preset.value ? " is-selected" : ""}`}
                      style={{ background: preset.value === "transparent" ? "transparent" : preset.value }}
                      aria-label={t(preset.key as TranslationKey)}
                      title={t(preset.key as TranslationKey)}
                      onClick={() => {
                        patchBackground({ color: preset.value });
                        if (skin.background?.kind === "none") {
                          patchBackground({ kind: "color" });
                        }
                      }}
                    />
                  ))}
                  <input
                    type="text"
                    className="skin-paint-input"
                    value={background.color ?? ""}
                    placeholder="#1b1a18"
                    onChange={(event) => patchBackground({ color: event.target.value })}
                  />
                </div>
                {background.color && !isPaintColor(background.color) ? (
                  <p className="settings-status is-error" role="alert">
                    {t("settings.appearance.errorPaint")}
                  </p>
                ) : null}
              </div>

              {background.kind === "texture" ? (
                <label className="field">
                  <span className="field-label">{t("settings.appearance.textureLabel")}</span>
                  <select
                    value={background.texture ?? "dots"}
                    onChange={(event) =>
                      patchBackground({ texture: event.target.value as TextureId })
                    }
                  >
                    {TEXTURE_IDS.map((texture) => (
                      <option key={texture} value={texture}>
                        {t(`settings.appearance.texture.${texture}` as TranslationKey)}
                      </option>
                    ))}
                  </select>
                </label>
              ) : null}

              {background.kind === "image" ? (
                <div className="field">
                  <span className="field-label">{t("settings.appearance.imageLabel")}</span>
                  <div className="skin-image-row">
                    <label className={`ghost-button${imageBusy ? " is-disabled" : ""}`}>
                      {imageBusy
                        ? t("settings.appearance.imageReading")
                        : t("settings.appearance.imageChoose")}
                      <input
                        ref={imageInput}
                        type="file"
                        accept="image/png,image/jpeg,image/webp"
                        hidden
                        disabled={imageBusy}
                        onChange={(event) => {
                          void pickImage(event.target.files?.[0]);
                          event.target.value = "";
                        }}
                      />
                    </label>
                    {background.image ? (
                      <button
                        type="button"
                        className="ghost-button danger-text"
                        onClick={() => patchBackground({ image: null })}
                      >
                        {t("settings.appearance.imageRemove")}
                      </button>
                    ) : null}
                  </div>
                  <p className="settings-hint">{t("settings.appearance.imageHint")}</p>
                </div>
              ) : null}

              <label className="field">
                <span className="field-label">
                  {t("settings.appearance.overlayLabel")}
                </span>
                <input
                  type="range"
                  min="0"
                  max="1"
                  step="0.05"
                  value={background.overlay}
                  onChange={(event) =>
                    patchBackground({ overlay: Number(event.target.value) })
                  }
                />
                <span className="settings-hint">
                  {t("settings.appearance.overlayHint", {
                    percent: String(Math.round(background.overlay * 100)),
                  })}
                </span>
              </label>
            </>
          ) : null}
        </div>

        <div className="skin-editor-preview">
          <span className="skin-editor-preview-label">{t("settings.appearance.previewLabel")}</span>
          <span className="skin-preview is-large" style={previewStyle} aria-hidden="true">
            <span className="skin-preview-side">
              <span className="skin-preview-line" />
              <span className="skin-preview-line is-short" />
              <span className="skin-preview-line" />
            </span>
            <span className="skin-preview-main">
              <span className="skin-preview-title" />
              <span className="skin-preview-bubble" />
              <span className="skin-preview-bubble is-accent" />
            </span>
          </span>
        </div>
      </div>

      {error ? (
        <p className="dialog-error" role="alert">
          {error}
        </p>
      ) : null}
    </Modal>
  );
}
