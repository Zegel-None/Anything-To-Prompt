import * as React from "react";
import { createRoot } from "react-dom/client";
import "./styles.css";
import WizardApp from "./WizardApp";

createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <WizardApp />
  </React.StrictMode>,
);
