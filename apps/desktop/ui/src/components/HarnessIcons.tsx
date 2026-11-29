import type { FC } from "react";
import type { HarnessId } from "../harnesses";

export const HarnessIcon: FC<{ id: HarnessId; className?: string }> = ({
  id,
  className = "size-4",
}) => {
  switch (id) {
    case "dsh":
      return (
        <svg viewBox="0 0 20 20" fill="none" className={className} aria-hidden="true">
          <path
            d="M4.2 12.6C4.2 8.9 7.1 6 10.9 6c2.6 0 4.9 1.5 5.6 3.9-.9-.3-1.8-.2-2.6.3-.6.4-.9 1.1-.7 1.8.2.8.9 1.3 1.7 1.4-1.1 1.4-2.8 2.2-4.8 2.2-3.4 0-5.9-1.1-5.9-3Z"
            fill="#4D6BFE"
          />
          <circle cx="8.6" cy="9.9" r="1.15" fill="#F8FAFC" />
        </svg>
      );
    case "codex":
      return (
        <svg viewBox="0 0 20 20" fill="none" className={className} aria-hidden="true">
          <circle cx="10" cy="10" r="7.2" stroke="currentColor" strokeWidth="1.5" />
          <path
            d="M7.8 7.5 10.6 10l-2.8 2.5M11.6 12.5h2.2"
            stroke="currentColor"
            strokeWidth="1.5"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      );
    case "claude":
      return (
        <svg viewBox="0 0 20 20" fill="none" className={className} aria-hidden="true">
          <path
            d="M10 2.6v14.8M2.6 10h14.8M4.8 4.8l10.4 10.4M15.2 4.8 4.8 15.2"
            stroke="#C96442"
            strokeWidth="1.75"
            strokeLinecap="round"
          />
        </svg>
      );
    case "antigravity":
      return (
        <svg viewBox="0 0 20 20" fill="none" className={className} aria-hidden="true">
          <path
            d="M10 3.2 16 15.8c.2.4-.2.8-.6.6L10 13.7l-5.4 2.7c-.4.2-.8-.2-.6-.6L10 3.2Z"
            fill="#5B8DEF"
          />
        </svg>
      );
  }
};
