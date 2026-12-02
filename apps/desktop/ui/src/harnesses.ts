export type HarnessId = "dsh" | "codex" | "claude" | "antigravity";

export type PickCapsuleCategory =
  | "text"
  | "button"
  | "background"
  | "table"
  | "image"
  | "icon"
  | "window"
  | "log"
  | "code"
  | "region";

export interface PickAttachment {
  id: string;
  title: string;
  appName: string;
  kind: "button" | "region" | "table";
  resolution: string;
  accentColor: string;
  category?: PickCapsuleCategory | string;
  categoryLabel?: string;
  seq?: number;
  summary?: string;
  imagePaths?: string[];
  promptText?: string;
}

export interface ChatTurn {
  id: string;
  role: "user" | "assistant";
  text: string;
  attachments?: PickAttachment[];
}
