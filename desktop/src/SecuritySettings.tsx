import { useI18n } from "./i18n";

/**
 * Settings → Security (ADR-0091).
 *
 * A read-only list of what CowBot enforces in code and what it only tells the
 * model. Every line names a check that exists in this build; the screen is not
 * a policy editor and has no toggles.
 */
export default function SecuritySettings() {
  const { t } = useI18n();
  return (
    <section className="settings-section" aria-labelledby="settings-security">
      <div className="settings-section-head">
        <h3 id="settings-security">{t("settings.security.title")}</h3>
        <p className="settings-hint">{t("settings.security.hint")}</p>
      </div>

      <div className="settings-card">
        <h4>{t("settings.security.enforcedTitle")}</h4>
        <ul className="settings-list security-list">
          <li>{t("settings.security.enforcedAskers")}</li>
          <li>{t("settings.security.enforcedPlan")}</li>
          <li>{t("settings.security.enforcedApprovals")}</li>
          <li>{t("settings.security.enforcedPackage")}</li>
        </ul>
      </div>

      <div className="settings-card">
        <h4>{t("settings.security.toldTitle")}</h4>
        <ul className="settings-list security-list">
          <li>{t("settings.security.toldExternal")}</li>
          <li>{t("settings.security.toldMemory")}</li>
          <li>{t("settings.security.toldCapabilities")}</li>
        </ul>
      </div>
    </section>
  );
}
