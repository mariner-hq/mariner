import type { ReactNode } from "react";
import { Info, TriangleAlert, WifiOff } from "lucide-react";
import { cn } from "@/lib/utils";

export interface BannerProps {
  variant?: "info" | "warning" | "error" | "offline" | "neutral";
  children: ReactNode;
  role?: "status" | "alert";
  className?: string;
}

/** Slim top-of-page banner for offline, warning and error states. */
export function Banner({ variant = "info", children, role = "status", className }: BannerProps) {
  const Icon = variant === "offline" ? WifiOff : variant === "warning" || variant === "error" ? TriangleAlert : Info;
  return (
    <div
      role={role}
      className={cn(
        "flex items-center gap-2 px-4 py-2 text-sm",
        variant === "info" && "bg-secondary-container text-on-secondary-container",
        variant === "warning" && "bg-tertiary-container text-on-tertiary-container",
        variant === "error" && "bg-error-container text-on-error-container",
        variant === "offline" && "bg-surface-container-high text-on-surface-variant border-b border-outline-variant",
        variant === "neutral" && "bg-surface-bright text-on-surface-variant border-b border-outline-variant",
        className,
      )}
    >
      <Icon className="h-4 w-4 shrink-0" />
      <span className="min-w-0 flex-1">{children}</span>
    </div>
  );
}
