import { useState } from "react";
import type { FormEvent } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";

import { officialSignIn, officialSignOut, officialStatus, officialUseKey } from "./api";
import { errorMessage, officialFailure } from "./errors";
import { t, type TranslationKey } from "./i18n/catalog";
import type { ModelProvider, ModelSettings, OfficialStatus } from "./types";

interface OfficialAccountCardProps {
  /// `null` while the first read is still in flight.
  status: OfficialStatus | null;
  /// The provider CowBot created, when one exists.
  provider: ModelProvider | null;
  /// A command answered with new settings.
  onProvider: (settings: ModelSettings, message: string | null) => void;
  onStatus: (status: OfficialStatus) => void;
  /// Opens the catalogue the two lesser links point at.
  onUseCatalogue: () => void;
  /// A command is already running elsewhere on this screen.
  disabled: boolean;
}

/// A failure with copy of its own for the kind, and the gateway's words under it.
const failureKeys: Record<string, TranslationKey> = {
  unauthorized: "models.official.error.unauthorized",
  disabled: "models.official.error.disabled",
  throttled: "models.official.error.throttled",
  conflict: "models.official.error.conflict",
  gone: "models.official.error.gone",
  unavailable: "models.official.error.unavailable",
  malformed: "models.official.error.malformed",
};

function officialMessage(error: unknown): string {
  const failure = officialFailure(error);
  if (!failure) return errorMessage(error);
  const key = failureKeys[failure.kind];
  return key ? t(key) : failure.message;
}

/// CowBot's own relay, offered first (ADR-0079).
///
/// The account is the website's, so signing in here is the whole setup: CowBot
/// creates a key for this device and arranges the provider around it. The key
/// is never shown, and the provider it makes cannot be edited like a manual
/// one, so this card is the only place it is managed.
///
/// The two links below it are the other ways in, deliberately smaller: a key
/// the user made on cowbot.top, and any other vendor's API.
export default function OfficialAccountCard({
  status,
  provider,
  onProvider,
  onStatus,
  onUseCatalogue,
  disabled,
}: OfficialAccountCardProps) {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [keyOpen, setKeyOpen] = useState(false);
  const [apiKey, setApiKey] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const signedIn = status?.signed_in ?? false;
  const keyOnly = !signedIn && provider !== null;
  const working = busy !== null || disabled;

  async function refreshStatus(settings: ModelSettings, message: string | null) {
    onProvider(settings, message);
    onStatus(await officialStatus());
  }

  async function handleSignIn(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setBusy("sign-in");
    setError(null);
    try {
      const settings = await officialSignIn(username.trim(), password);
      setPassword("");
      await refreshStatus(settings, t("models.official.notice.signedIn"));
    } catch (error) {
      // The card keeps its form: a wrong password is corrected, not retyped
      // from a blank screen.
      setError(officialMessage(error));
    } finally {
      setBusy(null);
    }
  }

  async function handleSignOut() {
    setBusy("sign-out");
    setError(null);
    try {
      const settings = await officialSignOut();
      await refreshStatus(settings, t("models.official.notice.removed"));
    } catch (error) {
      setError(officialMessage(error));
    } finally {
      setBusy(null);
    }
  }

  async function handleUseKey(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setBusy("use-key");
    setError(null);
    try {
      const settings = await officialUseKey(apiKey);
      setApiKey("");
      setKeyOpen(false);
      await refreshStatus(settings, t("models.official.notice.keySaved"));
    } catch (error) {
      setError(officialMessage(error));
    } finally {
      setBusy(null);
    }
  }

  function handleManage() {
    if (!status?.account_url) return;
    openUrl(status.account_url).catch((error) => setError(errorMessage(error)));
  }

  return (
    <section className="official-card" aria-labelledby="official-card-title">
      {signedIn ? (
        <>
          <div className="official-card-head">
            <h4 id="official-card-title" className="settings-card-title">
              {t("models.official.signedInAs", {
                name: status?.username ?? "",
              })}
            </h4>
          </div>
          <p className="settings-card-body">
            {provider?.model
              ? t("models.official.activeModel", { model: provider.model })
              : t("models.official.noModel")}
          </p>
          <div className="settings-card-foot">
            <span className="settings-meta-inline">
              {t("models.official.providerMeta", {
                count: provider?.models.length ?? 0,
              })}
            </span>
            <div className="settings-card-actions">
              <button
                type="button"
                className="text-button"
                onClick={handleManage}
                disabled={working}
              >
                {t("models.official.manage")}
              </button>
              <button
                type="button"
                className="ghost-button"
                onClick={() => void handleSignOut()}
                disabled={working}
              >
                {busy === "sign-out"
                  ? t("models.official.signingOut")
                  : t("models.official.signOut")}
              </button>
            </div>
          </div>
        </>
      ) : keyOnly ? (
        <>
          <h4 id="official-card-title" className="settings-card-title">
            {t("models.official.keyOnlyTitle")}
          </h4>
          <p className="settings-card-body">{t("models.official.keyOnlyBody")}</p>
          <div className="settings-card-foot">
            <span className="settings-meta-inline">
              {provider?.model
                ? t("models.official.activeModel", { model: provider.model })
                : t("models.official.noModel")}
            </span>
            <div className="settings-card-actions">
              <button
                type="button"
                className="ghost-button"
                onClick={() => void handleSignOut()}
                disabled={working}
              >
                {busy === "sign-out"
                  ? t("models.official.signingOut")
                  : t("models.official.remove")}
              </button>
            </div>
          </div>
          {/* The account is the recommended state, so the key-only one offers a
              way across without the user guessing that removing first is it. */}
          <button
            type="button"
            className="text-button official-link"
            onClick={() => void handleSignOut()}
            disabled={working}
          >
            {t("models.official.switchToAccount")}
          </button>
        </>
      ) : (
        <form className="official-form" onSubmit={handleSignIn}>
          <div className="official-card-head">
            <h4 id="official-card-title" className="settings-card-title">
              {t("models.official.title")}
            </h4>
            <span className="settings-badge settings-badge-active">
              {t("models.official.badge")}
            </span>
          </div>
          <p className="settings-card-body">{t("models.official.hint")}</p>
          <div className="settings-form-row">
            <label className="field">
              <span>{t("models.official.username")}</span>
              <input
                value={username}
                onChange={(event) => setUsername(event.target.value)}
                autoComplete="username"
                disabled={working}
              />
            </label>
            <label className="field">
              <span>{t("models.official.password")}</span>
              <input
                type="password"
                value={password}
                onChange={(event) => setPassword(event.target.value)}
                autoComplete="current-password"
                disabled={working}
              />
            </label>
          </div>
          <div className="form-actions">
            <button
              type="submit"
              className="primary-button"
              disabled={working || !username.trim() || !password}
            >
              {busy === "sign-in"
                ? t("models.official.signingIn")
                : t("models.official.signIn")}
            </button>
            <button type="button" className="text-button" onClick={handleManage} disabled={working}>
              {t("models.official.createAccount")}
            </button>
          </div>
        </form>
      )}

      {error ? (
        <p className="settings-status is-error" role="alert">
          {error}
        </p>
      ) : null}

      {!signedIn ? (
        keyOpen ? (
          <form className="official-form official-key-form" onSubmit={handleUseKey}>
            <label className="field">
              <span>{t("models.official.keyLabel")}</span>
              <input
                type="password"
                value={apiKey}
                onChange={(event) => setApiKey(event.target.value)}
                placeholder="sk-…"
                autoComplete="off"
                autoFocus
                disabled={working}
              />
            </label>
            <p className="settings-hint">{t("models.official.keyHint")}</p>
            <div className="form-actions">
              <button
                type="submit"
                className="primary-button"
                disabled={working || !apiKey.trim()}
              >
                {busy === "use-key"
                  ? t("models.official.keyUsing")
                  : t("models.official.keyUse")}
              </button>
              <button
                type="button"
                className="text-button"
                onClick={() => {
                  setKeyOpen(false);
                  setApiKey("");
                  setError(null);
                }}
                disabled={working}
              >
                {t("models.official.cancel")}
              </button>
            </div>
          </form>
        ) : (
          <button
            type="button"
            className="text-button official-link"
            onClick={() => {
              setKeyOpen(true);
              setError(null);
            }}
            disabled={working}
          >
            {t("models.official.useKey")}
          </button>
        )
      ) : null}

      <button
        type="button"
        className="text-button official-link official-link-weak"
        onClick={onUseCatalogue}
        disabled={working}
      >
        {t("models.official.otherProviders")}
      </button>
    </section>
  );
}
