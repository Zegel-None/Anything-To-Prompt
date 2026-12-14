import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import PreviewApp from "./previewEntry";
import DesktopBarApp from "./DesktopBarApp";
import SettingsWindowApp from "./SettingsWindowApp";
import { isDesktopStageMode } from "./tauriBridge";

const params =
  typeof window !== "undefined" ? new URLSearchParams(window.location.search) : null;
const view = params?.get("view");
const desktopStage = isDesktopStageMode();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {view === "settings" ? (
      <SettingsWindowApp />
    ) : desktopStage ? (
      <DesktopBarApp />
    ) : (
      <PreviewApp />
    )}
  </StrictMode>,
);
