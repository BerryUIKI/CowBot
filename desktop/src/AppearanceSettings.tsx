import { useMemo, useState } from "react";

import { errorMessage } from "./errors";
import { useI18n } from "./i18n";
import { skins, skinTokens, useAppearance, type ResolvedMode, type SkinId } from "./appearance";
import type { SkinMode } from "./types";

/**
 * Settings → Appearance.
 *
 * A skin is a visual style and every skin has a light and a dark palette, so
 * this page presents two independent choices: the mode (light, dark, or follow
 * the system) and the skin. Each card previews the skin in the mode that is
 * currently resolved, so what is on screen is what the user would get.
 */

const modeOptions: { id: SkinMode; labelKey: "settings.appearance.modeLight" | "settings.appearance.modeDark" | "settings.appearance.modeSystem" }[] = [
  { id: "light", labelKey: "settings.appearance.modeLight" },
  { id: "dark", labelKey: "settings.appearance.modeDark" },
  { id: "system", labelKey: "settings.appearance.modeSystem" },
];

function ModeIcon({ mode }: { mode: SkinMode }) {
  if (mode === "light") {
    return (
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
        <circle cx="12" cy="12" r="4" />
        <path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" />
      </svg>
    );
  }
  if (mode === "dark") {
    return (
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
        <path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8Z" />
      </svg>
    );
  }
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
      <rect x="3" y="4" width="18" height="13" rx="2" />
      <path d="M8 21h8M12 17v4" />
    </svg>
  );
}

function SkinPreview({ id, mode }: { id: SkinId; mode: ResolvedMode }) {
  const tokens = skinTokens(id, mode);
  const style = {
    "--preview-bg": tokens["--ink"] ?? "#272622",
    "--preview-panel": tokens["--ink-panel"] ?? "#242320",
    "--preview-raised": tokens["--ink-raised"] ?? "#2e2c27",
    "--preview-text": tokens["--paper"] ?? "#f0eee7",
    "--preview-dim": tokens["--paper-dim"] ?? "#b8b3a7",
    "--preview-accent": tokens["--brass"] ?? "#c9a66b",
    "--preview-accent-ink": tokens["--brass-ink"] ?? "#24221d",
    "--preview-sidebar": tokens["--chrome-bg"] ?? "#2b2924",
    "--preview-radius": tokens["--radius-md"] ?? "8px",
    "--preview-serif": tokens["--serif"] ?? "serif",
  } as React.CSSProperties;
  return (
    <span className="skin-preview" style={style} aria-hidden="true">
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
  );
}

export default function AppearanceSettings() {
  const { t } = useI18n();
  const { mode, resolvedMode, activeSkin, setMode, setActiveSkin } = useAppearance();
  const [error, setError] = useState<string | null>(null);

  const resolvedLabel = useMemo(
    () =>
      resolvedMode === "light"
        ? t("settings.appearance.resolvedLight")
        : t("settings.appearance.resolvedDark"),
    [resolvedMode, t],
  );

  async function chooseMode(next: SkinMode) {
    setError(null);
    try {
      await setMode(next);
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  async function chooseSkin(id: string) {
    setError(null);
    try {
      await setActiveSkin(id);
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  return (
    <section className="settings-section" aria-labelledby="settings-appearance">
      <div className="settings-section-head">
        <h3 id="settings-appearance">{t("settings.appearance.title")}</h3>
        <p className="settings-hint">{t("settings.appearance.hint")}</p>
      </div>

      <div className="settings-language">
        <div>
          <span className="settings-card-title">
            {t("settings.appearance.modeTitle")}
          </span>
          <p className="settings-hint">
            {t("settings.appearance.modeHint", { mode: resolvedLabel })}
          </p>
        </div>
        <div
          className="mode-switch"
          role="radiogroup"
          aria-label={t("settings.appearance.modeTitle")}
        >
          {modeOptions.map((option) => (
            <button
              key={option.id}
              type="button"
              role="radio"
              aria-checked={mode === option.id}
              className={`mode-switch-option${mode === option.id ? " is-active" : ""}`}
              onClick={() => void chooseMode(option.id)}
            >
              <ModeIcon mode={option.id} />
              <span>{t(option.labelKey)}</span>
            </button>
          ))}
        </div>
      </div>

      <div className="settings-subsection">
        <div>
          <span className="settings-card-title">
            {t("settings.appearance.skinTitle")}
          </span>
          <p className="settings-hint">{t("settings.appearance.skinHint")}</p>
        </div>
        <div
          className="skin-grid"
          role="radiogroup"
          aria-label={t("settings.appearance.skinTitle")}
        >
          {skins.map((skin) => {
            const selected = skin.id === activeSkin;
            return (
              <button
                key={skin.id}
                type="button"
                role="radio"
                aria-checked={selected}
                className={`skin-card${selected ? " is-selected" : ""}`}
                onClick={() => void chooseSkin(skin.id)}
              >
                <SkinPreview id={skin.id} mode={resolvedMode} />
                <span className="skin-card-foot">
                  <span className="skin-card-name">{skin.name}</span>
                  {selected ? (
                    <svg
                      className="skin-card-check"
                      viewBox="0 0 24 24"
                      fill="none"
                      stroke="currentColor"
                      strokeWidth="2"
                      aria-hidden="true"
                    >
                      <path d="m5 12 5 5L20 7" />
                    </svg>
                  ) : null}
                </span>
              </button>
            );
          })}
        </div>
      </div>

      {error ? (
        <p className="settings-status is-error" role="alert">
          {error}
        </p>
      ) : null}
    </section>
  );
}
