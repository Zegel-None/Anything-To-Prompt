import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import App from "./App";
import DesktopBarApp from "./DesktopBarApp";
import { isDesktopStageMode } from "./tauriBridge";

const desktopStage = isDesktopStageMode();

createRoot(document.getElementById("root")!).render(
  <StrictMode>{desktopStage ? <DesktopBarApp /> : <App />}</StrictMode>,
);
