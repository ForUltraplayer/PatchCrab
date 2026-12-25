/**
 * @file main.tsx
 * @brief React 루트 마운트 진입점
 */
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import { reportUiError } from "./api.ts";
import { App } from "./App.tsx";
import { watchUiErrors } from "./uiErrors.ts";

watchUiErrors(reportUiError);

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
