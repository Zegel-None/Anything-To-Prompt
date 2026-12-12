import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import PreviewApp from "./previewEntry";
import DesktopBarApp from "./DesktopBarApp";
import { isDesktopStageMode } from "./tauriBridge";

const desktopStage = isDesktopStageMode();

createRoot(document.getElementById("root")!).render(
  <StrictMode>{desktopStage ? <DesktopBarApp /> : <PreviewApp />}</StrictMode>,
);
