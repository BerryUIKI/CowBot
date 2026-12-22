import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import App from "./App";
import StartupGate from "./StartupGate";
import {
  AppearanceProvider,
  applyAppearance,
  readCachedAppearance,
  resolveMode,
  setCustomSkins,
} from "./appearance";
import { I18nProvider } from "./i18n";
import { UiPreferencesProvider } from "./uiPreferences";
import "./styles.css";
import "./automation.css";

// Paint the cached skin before the first render so a restart into a light skin
// never flashes the dark fallback. `index.html` already set the mode attributes;
// this applies the palette itself.
const cached = readCachedAppearance();
if (cached.custom) setCustomSkins([cached.custom]);
applyAppearance(
  cached.skin,
  resolveMode(cached.mode, window.matchMedia("(prefers-color-scheme: dark)").matches),
);

createRoot(document.getElementById("root") as HTMLElement).render(
  <StrictMode>
    <I18nProvider>
      <AppearanceProvider>
        <UiPreferencesProvider>
          <StartupGate>
            <App />
          </StartupGate>
        </UiPreferencesProvider>
      </AppearanceProvider>
    </I18nProvider>
  </StrictMode>,
);
