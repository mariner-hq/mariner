import type { ReactNode } from "react";

/** One settings row — label on the left, control on the right. */
export function SettingsRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-4 rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3.5">
      <span className="text-sm font-medium text-on-surface">{label}</span>
      {children}
    </div>
  );
}
