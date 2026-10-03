import { ShellRail } from "@/components/shell/ShellRail";
import { KidShell } from "@/features/personas/KidShell";
import { GrandparentShell } from "@/features/personas/GrandparentShell";
import type { PersonaKind } from "@/features/personas/lib/persona";

export interface PersonaShellProps {
  kind: PersonaKind;
  isAdmin: boolean;
  /** Standard rail dock state; persona rails are always expanded. */
  collapsed: boolean;
}

/** Picks the navigation shell for the profile's persona. `standard` keeps the
 *  collapsible rail; kid and grandparent use their simplified variants. */
export function PersonaShell({ kind, isAdmin, collapsed }: PersonaShellProps) {
  if (kind === "kid") return <KidShell isAdmin={isAdmin} />;
  if (kind === "grandparent") return <GrandparentShell isAdmin={isAdmin} />;
  return <ShellRail isAdmin={isAdmin} collapsed={collapsed} />;
}
