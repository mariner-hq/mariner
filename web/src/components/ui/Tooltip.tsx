import { cn } from "@/lib/utils";
import {
  type ReactElement,
  type ReactNode,
  cloneElement,
  isValidElement,
  useId,
  useState,
} from "react";

interface TooltipProps {
  content: ReactNode;
  children: ReactNode;
  side?: "top" | "bottom" | "left" | "right";
  className?: string;
}

/** A hover/focus tooltip. The bubble is `role="tooltip"` and the trigger gets
 *  `aria-describedby` while open, so keyboard and screen-reader users reach
 *  the same content as mouse users — the trigger itself must be focusable and
 *  carry an accessible name (e.g. an icon wrapped in a labelled button). */
export function Tooltip({ content, children, side = "top", className }: TooltipProps) {
  const [open, setOpen] = useState(false);
  const id = useId();
  // Inject the description reference onto the trigger element while the
  // bubble is visible; non-element children (rare) render as-is.
  const trigger = isValidElement(children)
    ? cloneElement(children as ReactElement<{ "aria-describedby"?: string }>, {
        "aria-describedby": open ? id : undefined,
      })
    : children;
  return (
    <div
      className={cn("relative inline-flex", className)}
      onMouseEnter={() => setOpen(true)}
      onMouseLeave={() => setOpen(false)}
      onFocus={() => setOpen(true)}
      onBlur={() => setOpen(false)}
    >
      {trigger}
      {open && (
        <div
          id={id}
          role="tooltip"
          className={cn(
            "absolute z-50 w-max max-w-md rounded-lg border border-outline-variant/40 bg-surface-container-high px-3 py-2 text-sm text-on-surface shadow-lg",
            side === "top" && "bottom-full mb-2",
            side === "bottom" && "top-full mt-2",
            side === "left" && "right-full mr-2",
            side === "right" && "left-full ml-2",
          )}
        >
          {content}
        </div>
      )}
    </div>
  );
}
