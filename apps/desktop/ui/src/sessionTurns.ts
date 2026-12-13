import { sameTarget, type Target } from "./quickSessions";
import {
  parseApprovalRequestPayload,
  toBackendHarness,
  type HarnessStreamEventPayload,
  type HarnessApprovalRequestPayload,
} from "./tauriBridge";
import type { ChatTurn } from "./harnesses";
import type { CommandSelection } from "./commandMatrix";

export interface Receipt {
  id: string;
  origin: CommandSelection;
  assigned?: string;
  accepted: boolean;
  completed?: boolean;
  userId: string;
}

export function reduceReply(messages: ChatTurn[], evt: HarnessStreamEventPayload): ChatTurn[] {
  const id = "a-" + evt.turnId;
  if (evt.kind === "error")
    return [
      ...messages,
      { id: id + "-err", role: "assistant", text: "⚠️ " + (evt.error || "执行失败") },
    ];
  const index = messages.findIndex((m) => m.id === id);
  const old = messages[index]?.text || "";
  let text = old;
  if (evt.kind === "tool" && evt.toolName) text += "\n> 工具调用：`" + evt.toolName + "`\n";
  else if (evt.kind === "delta") text += evt.text || "";
  else if (evt.kind === "replace") text = evt.text || "";
  else if (evt.kind === "completed" && evt.text && !old.trim()) text = evt.text;
  else return messages;
  if (index === -1) return [...messages, { id, role: "assistant", text }];
  const next = messages.slice();
  next[index] = { ...next[index], text };
  return next;
}

interface Background {
  target: Target;
  receipt: Receipt;
  messages: ChatTurn[];
  approval: HarnessApprovalRequestPayload | null;
  done: boolean;
}

// Background responses stay in memory. Never write message data to quick-sessions.json.
export class SessionTurns {
  private readonly turns = new Map<string, Background>();

  park(target: Target, receipt: Receipt, messages: ChatTurn[]) {
    this.turns.set(receipt.id, { target, receipt, messages, approval: null, done: false });
  }

  find(target: Target) {
    return Array.from(this.turns.values()).find((t) => sameTarget(t.target, target));
  }

  resume(target: Target) {
    const turn = this.find(target);
    if (turn) this.turns.delete(turn.receipt.id);
    return turn;
  }

  receive(evt: HarnessStreamEventPayload) {
    const turn = this.turns.get(evt.turnId);
    if (!turn || turn.done || evt.harness !== toBackendHarness(turn.target.harness)) return;
    if (evt.kind === "approval_request") turn.approval = parseApprovalRequestPayload(evt.text);
    if (evt.kind === "approval_resolved" && (!evt.text || turn.approval?.approvalId === evt.text))
      turn.approval = null;
    turn.messages = reduceReply(turn.messages, evt);
    if (evt.kind === "completed" || evt.kind === "error") {
      turn.done = true;
      turn.approval = null;
      const finished = Array.from(this.turns.values()).filter((t) => t.done);
      for (const old of finished.slice(0, -8)) this.turns.delete(old.receipt.id);
    }
    return turn;
  }
}
