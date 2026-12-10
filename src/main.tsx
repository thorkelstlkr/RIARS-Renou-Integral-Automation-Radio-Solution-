import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { i18nReady } from "./i18n";
import "./styles/global.css";
import { hideBrowserChrome } from "./browserChrome";

hideBrowserChrome();

// The saved language is loaded before the first paint, so nothing shows in English first.
void i18nReady.finally(() => {
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
});
