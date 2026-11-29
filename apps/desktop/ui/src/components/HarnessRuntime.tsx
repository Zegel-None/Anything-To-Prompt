import { type FC, type ReactNode } from "react";
import {
  AssistantRuntimeProvider,
  useExternalStoreRuntime,
  type AppendMessage,
  type ThreadMessageLike,
} from "@assistant-ui/react";
import type { ChatTurn } from "../harnesses";

interface HarnessRuntimeProps {
  messages: ChatTurn[];
  isRunning: boolean;
  onSendText: (text: string) => void;
  onCancel?: () => void;
  children: ReactNode;
}

const convertMessage = (turn: ChatTurn): ThreadMessageLike => ({
  id: turn.id,
  role: turn.role,
  content: [{ type: "text", text: turn.text }],
  metadata: {
    custom: {
      attachments: turn.attachments ?? [],
    },
  },
});

export const HarnessRuntime: FC<HarnessRuntimeProps> = ({
  messages,
  isRunning,
  onSendText,
  onCancel,
  children,
}) => {
  const runtime = useExternalStoreRuntime<ChatTurn>({
    messages,
    isRunning,
    convertMessage,
    onNew: async (message: AppendMessage) => {
      const textPart = message.content.find((part) => part.type === "text");
      if (!textPart || textPart.type !== "text") return;
      const trimmed = textPart.text.trim();
      if (!trimmed) return;
      onSendText(trimmed);
    },
    onCancel: async () => {
      onCancel?.();
    },
  });

  return (
    <AssistantRuntimeProvider runtime={runtime}>
      {children}
    </AssistantRuntimeProvider>
  );
};
