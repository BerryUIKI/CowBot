import { useCallback, useEffect, useState } from "react";
import type { FormEvent } from "react";

import { officialCredit, officialRedeem } from "./api";
import { errorMessage, officialFailure } from "./errors";
import { t, type TranslationKey } from "./i18n/catalog";
import type { OfficialCredit } from "./types";

interface OfficialCreditPanelProps {
  /// `true` while a signed-in account exists. A key the user made on
  /// `cowbot.top` carries no session, so the panel is not offered in that state.
  signedIn: boolean;
  /// A redeem code was accepted, so the connections list and the default
  /// selector may need re-reading elsewhere on the screen.
  busy: boolean;
}

/// A failure with copy of its own for the kind, and the gateway's words under it.
const failureKeys: Record<string, TranslationKey> = {
  unauthorized: "models.official.error.unauthorized",
  disabled: "models.official.error.disabled",
  throttled: "models.official.error.throttled",
  conflict: "models.official.credit.error.used",
  gone: "models.official.credit.error.expired",
  unavailable: "models.official.error.unavailable",
  malformed: "models.official.error.malformed",
};

function creditMessage(error: unknown): string {
  const failure = officialFailure(error);
  if (!failure) return errorMessage(error);
  const key = failureKeys[failure.kind];
  return key ? t(key) : failure.message;
}

/// The official API's own wallet (ADR-0079).
///
/// Deliberately separate from Settings → Server's credits: that wallet belongs
/// to a customer-deployed CowBot server (ADR-0077), this one belongs to the
/// account shared with `cowbot.top`. A device can hold both at once, so the
/// panel names which is which instead of showing a bare balance.
///
/// The empty state is the one every new account starts in — the gateway refuses
/// `/v1/*` with `402 Insufficient balance` until the balance is above zero — and
/// it is stated here rather than left for the first chat to fail against.
export default function OfficialCreditPanel({
  signedIn,
  busy,
}: OfficialCreditPanelProps) {
  const [credit, setCredit] = useState<OfficialCredit | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [code, setCode] = useState("");
  const [redeeming, setRedeeming] = useState(false);
  const [redeemError, setRedeemError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      setCredit(await officialCredit());
      setLoadError(null);
    } catch (error) {
      // A wallet read that fails leaves the panel as it was: a balance is
      // useful but a turn does not depend on it, so a network blip must not
      // empty the card.
      setLoadError(errorMessage(error));
    }
  }, []);

  useEffect(() => {
    if (!signedIn) {
      setCredit(null);
      return;
    }
    void refresh();
  }, [signedIn, refresh]);

  async function handleRedeem(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setRedeeming(true);
    setRedeemError(null);
    setNotice(null);
    try {
      const next = await officialRedeem(code.trim());
      setCredit(next);
      setCode("");
      setNotice(t("models.official.credit.redeemed"));
    } catch (error) {
      setRedeemError(creditMessage(error));
    } finally {
      setRedeeming(false);
    }
  }

  if (!signedIn) return null;

  const working = redeeming || busy;
  const empty = credit !== null && !credit.can_call;

  return (
    <section className="official-credit" aria-labelledby="official-credit-title">
      <h4 id="official-credit-title" className="settings-card-title">
        {t("models.official.credit.title")}
      </h4>
      <p className="settings-hint">{t("models.official.credit.hint")}</p>

      {credit ? (
        <dl className="settings-meta official-credit-meta">
          <div>
            <dt>{t("models.official.credit.balance")}</dt>
            <dd>${credit.balance_usd.toFixed(4)}</dd>
          </div>
          <div>
            <dt>{t("models.official.credit.available")}</dt>
            <dd>${credit.available_usd.toFixed(4)}</dd>
          </div>
          {credit.reserved_usd > 0 ? (
            <div>
              <dt>{t("models.official.credit.reserved")}</dt>
              <dd>${credit.reserved_usd.toFixed(4)}</dd>
            </div>
          ) : null}
        </dl>
      ) : null}

      {empty ? (
        <p className="settings-status is-error" role="alert">
          {t("models.official.credit.empty")}
        </p>
      ) : null}

      {credit?.redeem_enabled ? (
        <form className="settings-rule-form" onSubmit={handleRedeem}>
          <label className="field">
            <span>{t("models.official.credit.codeLabel")}</span>
            <input
              type="text"
              value={code}
              onChange={(event) => {
                setCode(event.target.value);
                setRedeemError(null);
              }}
              placeholder="CB-XXXX-XXXX-XXXX"
              spellCheck={false}
              autoComplete="off"
              disabled={working}
            />
          </label>
          <div className="form-actions">
            <button
              type="submit"
              className="primary-button"
              disabled={working || !code.trim()}
            >
              {redeeming
                ? t("models.official.credit.redeeming")
                : t("models.official.credit.redeem")}
            </button>
          </div>
        </form>
      ) : null}

      {redeemError ? (
        <p className="settings-status is-error" role="alert">
          {redeemError}
        </p>
      ) : null}
      {notice ? (
        <p className="settings-status is-ok" role="status">
          {notice}
        </p>
      ) : null}
      {loadError ? (
        <p className="settings-status is-error" role="alert">
          {loadError}
        </p>
      ) : null}

      {credit && credit.entries.length > 0 ? (
        <ul className="settings-ledger">
          {credit.entries.map((entry, index) => (
            <li key={`${entry.created_at}-${index}`}>
              <span>
                {entry.note ?? t(`models.official.credit.kind.${entry.kind}` as TranslationKey)}
              </span>
              <span className={entry.amount_usd < 0 ? "danger-text" : "is-ok"}>
                {entry.amount_usd >= 0 ? "+" : ""}$
                {entry.amount_usd.toFixed(4)}
              </span>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
