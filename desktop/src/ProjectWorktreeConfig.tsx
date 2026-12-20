import { useEffect, useState } from "react";

import { t } from "./i18n/catalog";
import type { Project } from "./types";

interface ProjectWorktreeConfigProps {
  project: Project;
  busy: boolean;
  onSave: (
    project: Project,
    sharedDirs: string[],
    setup: string | null,
    archive: string | null,
  ) => Promise<void>;
}

/**
 * Per-project worktree environment configuration (ADR-0092).
 *
 * Shared directories are cloned or linked into new worktrees; setup runs in a
 * new worktree during preparation and archive before discard. The commands run
 * in the checkout and do not change any conversation's permission mode.
 */
export default function ProjectWorktreeConfig({
  project,
  busy,
  onSave,
}: ProjectWorktreeConfigProps) {
  const [sharedDirs, setSharedDirs] = useState(
    project.worktree_shared_dirs.join("\n"),
  );
  const [setup, setSetup] = useState(project.worktree_setup ?? "");
  const [archive, setArchive] = useState(project.worktree_archive ?? "");

  useEffect(() => {
    setSharedDirs(project.worktree_shared_dirs.join("\n"));
    setSetup(project.worktree_setup ?? "");
    setArchive(project.worktree_archive ?? "");
  }, [
    project.id,
    project.worktree_shared_dirs,
    project.worktree_setup,
    project.worktree_archive,
  ]);

  async function save() {
    const dirs = sharedDirs
      .split("\n")
      .map((line) => line.trim())
      .filter((line) => line.length > 0);
    await onSave(
      project,
      dirs,
      setup.trim() ? setup.trim() : null,
      archive.trim() ? archive.trim() : null,
    );
  }

  return (
    <details className="project-worktree-config">
      <summary>{t("settings.projects.worktreeConfig")}</summary>
      <label className="field">
        <span>{t("settings.projects.sharedDirs")}</span>
        <textarea
          rows={2}
          value={sharedDirs}
          placeholder={t("settings.projects.sharedDirsPlaceholder")}
          onChange={(event) => setSharedDirs(event.target.value)}
        />
      </label>
      <label className="field">
        <span>{t("settings.projects.setupScript")}</span>
        <input
          value={setup}
          placeholder={t("settings.projects.setupPlaceholder")}
          onChange={(event) => setSetup(event.target.value)}
        />
      </label>
      <label className="field">
        <span>{t("settings.projects.archiveScript")}</span>
        <input
          value={archive}
          placeholder={t("settings.projects.archivePlaceholder")}
          onChange={(event) => setArchive(event.target.value)}
        />
      </label>
      <p className="settings-hint">{t("settings.projects.worktreeHint")}</p>
      <div className="form-actions">
        <button
          type="button"
          className="ghost-button"
          disabled={busy}
          onClick={() => void save()}
        >
          {busy
            ? t("settings.projects.savingConfig")
            : t("settings.projects.saveConfig")}
        </button>
      </div>
    </details>
  );
}
