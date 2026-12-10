import React from "react";
import ReactDOM from "react-dom/client";
import "../../src/styles/global.css";
import "./panel.css";
import "./i18n";
import App from "./App";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
