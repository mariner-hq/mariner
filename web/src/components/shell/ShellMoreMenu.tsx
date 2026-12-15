import { useNavigate } from "@tanstack/react-router";
import { Ellipsis, Shield } from "lucide-react";
import type { NavItem } from "@/components/shell/ShellNav";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/DropdownMenu";
import { strings } from "@/lib/strings";

export function ShellMoreMenu({
  items,
  isAdmin,
  above = false,
}: {
  items: readonly NavItem[];
  isAdmin: boolean;
  above?: boolean;
}) {
  const navigate = useNavigate();
  if (items.length === 0 && !isAdmin) return null;

  return (
    <DropdownMenu
      label={strings.shell.nav.more}
      side={above ? "top" : "bottom"}
      trigger={
        <span className="flex min-h-11 min-w-11 items-center justify-center rounded-lg px-2 text-on-surface-variant chrome-hover">
          <Ellipsis className="size-5" aria-hidden="true" />
        </span>
      }
    >
      {items.map(({ to, label, icon: Icon }) => (
        <DropdownMenuItem key={to} onSelect={() => void navigate({ to })}>
          <Icon className="size-4" aria-hidden="true" />
          {label}
        </DropdownMenuItem>
      ))}
      {isAdmin && (
        <DropdownMenuItem onSelect={() => void navigate({ to: "/admin" })}>
          <Shield className="size-4" aria-hidden="true" />
          {strings.shell.nav.admin}
        </DropdownMenuItem>
      )}
    </DropdownMenu>
  );
}
