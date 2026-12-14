import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { applyThemeMode, loadStoredThemeMode } from "./lib/theme";
import "./styles/app.css";

applyThemeMode(loadStoredThemeMode());

const rootElement = document.getElementById("root");
if (rootElement) {
  createRoot(rootElement).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
