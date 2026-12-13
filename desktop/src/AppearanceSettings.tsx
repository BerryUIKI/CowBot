import { useCallback, useMemo, useRef, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";

import { errorMessage } from "./errors";
import { useI18n } from "./i18n";
import {
  customSkinTokens,
  skins,
  skinTokens,
  useAppearance,
} from "./appearance";
import {
  BUILTIN_SKIN_IDS,
  emptySkin,
  validateSkin,
  type BuiltinSkinId,
  type CustomSkin,
} from "./customSkin";
import SkinEditor from "./SkinEditor";
import type { TranslationKey } from "./i18n";
import type { SkinMode } from "./types";

/**
 * Settings → Appearance.
 *
 * A skin is a visual style and every skin has a light and a dark palette, so
 * this page presents two independent choices: the mode (light, dark, or follow
 * the system) and the skin. Each card previews the skin in the mode that is
 * currently resolved, so what is on screen is what the user would get.
 *
 * Built-in skins sit above custom ones. A custom skin can be edited, exported,
 * or deleted, and a `.cowskin` file installs either from the file picker or by
 * dropping it anywhere on this section.
 */

const modeOptions: {
  id: SkinMode;
  labelKey:
    | "settings.appearance.modeLight"
    | "settings.appearance.modeDark"
    | "settings.appearance.modeSystem";
}[] = [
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

interface PreviewProps {
  tokens: Record<string, string>;
  page?: string | null;
  image?: string | null;
  large?: boolean;
}

function SkinPreview({ tokens, page, image, large = false }: PreviewProps) {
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
    "--preview-page": page ?? "transparent",
    "--preview-image": image ? `url("${image}")` : "none",
  } as React.CSSProperties;
  return (
    <span className={`skin-preview${large ? " is-large" : ""}`} style={style} aria-hidden="true">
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

function skinFileBase(name: string): string {
  const base = name.trim().replace(/[\\/:*?"<>|]+/g, "-") || "skin";
  return base.toLowerCase().endsWith(".cowskin") ? base : `${base}.cowskin`;
}

export default function AppearanceSettings() {
  const { t } = useI18n();
  const {
    mode,
    resolvedMode,
    activeSkin,
    customSkins,
    setMode,
    setActiveSkin,
    saveCustomSkin,
    deleteCustomSkin,
    importSkinFile,
    importSkinText,
    exportSkinFile,
  } = useAppearance();
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [editing, setEditing] = useState<CustomSkin | null | "new">(null);
  const [busy, setBusy] = useState(false);
  const [dragging, setDragging] = useState(false);
  const dragDepth = useRef(0);

  const resolvedLabel = useMemo(
    () =>
      resolvedMode === "light"
        ? t("settings.appearance.resolvedLight")
        : t("settings.appearance.resolvedDark"),
    [resolvedMode, t],
  );

  const customTokens = useMemo(
    () => Object.fromEntries(customSkins.map((skin) => [skin.id, customSkinTokens(skin, resolvedMode)])),
    [customSkins, resolvedMode],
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

  async function installFromPath(path: string) {
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      const skin = await importSkinFile(path);
      setNotice(t("settings.appearance.installed", { name: skin.name }));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  async function chooseFile() {
    let selected: string | null = null;
    try {
      selected = await open({
        title: t("settings.appearance.installTitle"),
        multiple: false,
        directory: false,
        filters: [{ name: t("settings.appearance.skinFilter"), extensions: ["cowskin"] }],
      });
    } catch (err) {
      setError(errorMessage(err));
      return;
    }
    if (typeof selected === "string") await installFromPath(selected);
  }

  async function installFromText(text: string) {
    setError(null);
    setNotice(null);
    setBusy(true);
    try {
      const skin = await importSkinText(text);
      setNotice(t("settings.appearance.installed", { name: skin.name }));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleDrop(event: React.DragEvent) {
    event.preventDefault();
    dragDepth.current = 0;
    setDragging(false);
    const file = event.dataTransfer.files?.[0];
    if (!file) return;
    if (!file.name.toLowerCase().endsWith(".cowskin")) {
      setError(t("settings.appearance.errorFileType"));
      return;
    }
    if (file.size > 4 * 1024 * 1024) {
      setError(t("settings.appearance.errorFileSize"));
      return;
    }
    await installFromText(await file.text());
  }

  async function handleExport(skin: CustomSkin) {
    setError(null);
    setNotice(null);
    let target: string | null = null;
    try {
      target = await save({
        title: t("settings.appearance.exportTitle"),
        defaultPath: skinFileBase(skin.name),
        filters: [{ name: t("settings.appearance.skinFilter"), extensions: ["cowskin"] }],
      });
    } catch (err) {
      setError(errorMessage(err));
      return;
    }
    if (!target) return;
    try {
      await exportSkinFile(skin.id, target);
      setNotice(t("settings.appearance.exported", { path: target }));
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  const handleSave = useCallback(
    async (skin: CustomSkin) => {
      const problem = validateSkin(skin);
      if (problem) {
        throw new Error(t(problem.key as TranslationKey));
      }
      await saveCustomSkin(skin);
      setEditing(null);
      setNotice(t("settings.appearance.saved", { name: skin.name }));
    },
    [saveCustomSkin, t],
  );

  async function handleDelete(skin: CustomSkin) {
    setError(null);
    setNotice(null);
    try {
      await deleteCustomSkin(skin.id);
      setNotice(t("settings.appearance.deleted", { name: skin.name }));
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  function createFromBase(base: BuiltinSkinId) {
    setEditing(emptySkin(t("settings.appearance.newSkinName"), base));
  }

  const dragHandlers = {
    onDragOver: (event: React.DragEvent) => {
      event.preventDefault();
      event.dataTransfer.dropEffect = "copy";
    },
    onDragEnter: (event: React.DragEvent) => {
      event.preventDefault();
      dragDepth.current += 1;
      setDragging(true);
    },
    onDragLeave: (event: React.DragEvent) => {
      event.preventDefault();
      dragDepth.current = Math.max(0, dragDepth.current - 1);
      if (dragDepth.current === 0) setDragging(false);
    },
    onDrop: (event: React.DragEvent) => void handleDrop(event),
  };

  return (
    <section
      className="settings-section"
      aria-labelledby="settings-appearance"
      {...dragHandlers}
    >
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
                <SkinPreview tokens={skinTokens(skin.id, resolvedMode)} />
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

      <div className="settings-subsection">
        <div>
          <span className="settings-card-title">
            {t("settings.appearance.customTitle")}
          </span>
          <p className="settings-hint">{t("settings.appearance.customHint")}</p>
        </div>
        {customSkins.length ? (
          <div
            className="skin-grid"
            role="radiogroup"
            aria-label={t("settings.appearance.customTitle")}
          >
            {customSkins.map((skin) => {
              const selected = skin.id === activeSkin;
              const tokens = customTokens[skin.id] ?? customSkinTokens(skin, resolvedMode);
              return (
                <div
                  key={skin.id}
                  className={`skin-card${selected ? " is-selected" : ""}`}
                >
                  <button
                    type="button"
                    role="radio"
                    aria-checked={selected}
                    className="skin-card-select"
                    onClick={() => void chooseSkin(skin.id)}
                  >
                    <SkinPreview
                      tokens={tokens}
                      page={
                        skin.background && skin.background.kind !== "none"
                          ? skin.background.color
                          : null
                      }
                      image={
                        skin.background?.kind === "image" ? skin.background.image : null
                      }
                    />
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
                  <span className="skin-card-actions">
                    <button
                      type="button"
                      className="ghost-button"
                      onClick={() => setEditing(skin)}
                    >
                      {t("settings.appearance.edit")}
                    </button>
                    <button
                      type="button"
                      className="ghost-button"
                      onClick={() => void handleExport(skin)}
                    >
                      {t("settings.appearance.export")}
                    </button>
                    <button
                      type="button"
                      className="ghost-button danger-text"
                      onClick={() => void handleDelete(skin)}
                    >
                      {t("settings.appearance.delete")}
                    </button>
                  </span>
                </div>
              );
            })}
          </div>
        ) : (
          <p className="settings-hint">{t("settings.appearance.noCustom")}</p>
        )}

        <div className="skin-install-row">
          <button
            type="button"
            className="ghost-button"
            onClick={() => setEditing("new")}
          >
            {t("settings.appearance.create")}
          </button>
          <button
            type="button"
            className="ghost-button"
            onClick={() => void chooseFile()}
            disabled={busy}
          >
            {busy ? t("settings.appearance.installing") : t("settings.appearance.install")}
          </button>
        </div>

        <div className={`skin-drop-hint${dragging ? " is-active" : ""}`}>
          {dragging
            ? t("settings.appearance.dropActive")
            : t("settings.appearance.dropHint")}
        </div>

        {customSkins.length === 0 && !dragging ? (
          <div className="skin-install-row">
            {BUILTIN_SKIN_IDS.map((id) => {
              const base = skins.find((skin) => skin.id === id);
              if (!base) return null;
              return (
                <button
                  key={id}
                  type="button"
                  className="ghost-button"
                  onClick={() => createFromBase(id)}
                >
                  {t("settings.appearance.derive", { name: base.name })}
                </button>
              );
            })}
          </div>
        ) : null}
      </div>

      {notice ? (
        <p className="settings-status" role="status">
          {notice}
        </p>
      ) : null}
      {error ? (
        <p className="settings-status is-error" role="alert">
          {error}
        </p>
      ) : null}

      {editing ? (
        <SkinEditor
          initial={editing === "new" ? null : editing}
          mode={resolvedMode}
          onCancel={() => setEditing(null)}
          onSave={handleSave}
        />
      ) : null}
    </section>
  );
}
