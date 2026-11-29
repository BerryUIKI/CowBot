import { useState } from "react";
import type { FormEvent } from "react";

import { updateUserProfile } from "./api";
import AvatarPicker from "./AvatarPicker";
import { errorMessage } from "./errors";
import { useI18n } from "./i18n";
import Modal from "./Modal";
import type { ClientSession } from "./types";

/**
 * The profile dialog the account menu opens.
 *
 * Edits the three things a person changes about themselves: name, email, and
 * picture. The picture is read and shrunk in the browser (see `AvatarPicker`),
 * so what crosses IPC is a `data:` URL the size of a thumbnail rather than a
 * file. Everything else — validation, storage, and what other members see — is
 * the same path an agent's profile already uses.
 */

interface ProfileDialogProps {
  session: ClientSession;
  onClose: () => void;
  onSaved: (session: ClientSession) => void;
}

export default function ProfileDialog({ session, onClose, onSaved }: ProfileDialogProps) {
  const { t } = useI18n();
  const [name, setName] = useState(session.user.name);
  const [email, setEmail] = useState(session.user.email);
  const [avatar, setAvatar] = useState(session.user.avatar);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const dirty =
    name !== session.user.name ||
    email !== session.user.email ||
    avatar !== session.user.avatar;

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy || !dirty) return;
    setBusy(true);
    setError(null);
    try {
      // Send the avatar only when it changed: an omitted field keeps whatever
      // the account has, which is what makes a rename safe.
      const updated = await updateUserProfile(
        name,
        email,
        avatar === session.user.avatar ? undefined : avatar,
      );
      onSaved(updated);
      onClose();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal
      title={t("profile.profileTitle")}
      onClose={onClose}
      footer={
        <>
          <button type="button" className="ghost-button" onClick={onClose} disabled={busy}>
            {t("app.dialog.cancel")}
          </button>
          <button
            type="submit"
            form="profile-form"
            className="primary-button"
            disabled={busy || !dirty || !name.trim() || !email.trim()}
          >
            {busy ? t("app.dialog.saving") : t("app.dialog.save")}
          </button>
        </>
      }
    >
      <form id="profile-form" className="dialog-form" onSubmit={handleSubmit}>
        <AvatarPicker
          value={avatar}
          onChange={setAvatar}
          label={t("profile.avatar")}
          name={name}
          disabled={busy}
          uploadLabel={t("profile.avatarUpload")}
          removeLabel={t("profile.avatarRemove")}
          errorLabel={t("profile.avatarError")}
        />
        <label className="field">
          <span>{t("settings.workspace.displayName")}</span>
          <input
            value={name}
            onChange={(event) => setName(event.target.value)}
            autoComplete="name"
            disabled={busy}
            maxLength={80}
          />
        </label>
        <label className="field">
          <span>{t("settings.workspace.email")}</span>
          <input
            type="email"
            value={email}
            onChange={(event) => setEmail(event.target.value)}
            autoComplete="email"
            disabled={busy}
          />
        </label>
        {error ? (
          <p className="dialog-error" role="alert">
            {error}
          </p>
        ) : null}
      </form>
    </Modal>
  );
}
