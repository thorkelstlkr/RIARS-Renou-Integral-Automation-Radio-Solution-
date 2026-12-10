import React from "react";
import ReactDOM from "react-dom/client";
import "../../src/styles/global.css";
import "./panel.css";
import { i18nReady } from "./i18n";
import App from "./App";

// The saved language is loaded before the first paint.
void i18nReady.finally(() => {
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
});
