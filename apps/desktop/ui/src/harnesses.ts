export type HarnessId = "dsh" | "codex" | "claude" | "antigravity" | "webcodex";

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

export interface PickScreenRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export type CapturedGeometry =
  | { shape: "rect"; rect: PickScreenRect }
  | {
      shape: "rotated_rect";
      cx: number;
      cy: number;
      w: number;
      h: number;
      angle_deg: number;
    }
  | { shape: "polyline"; points: [number, number][]; closed: boolean }
  | {
      shape: "edge_chain_3d";
      chains: [number, number][][];
      anchor: [number, number];
    }
  | { shape: "multi_node"; nodes: PickScreenRect[] };

export interface PickAttachment {
  id: string;
  title: string;
  displayName?: string;
  subtitle?: string;
  geometry?: CapturedGeometry;
  cuaReady?: boolean;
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
