import type { ReactNode } from "react";
import { AdminNav } from "@/components/admin/AdminNav";
import { useTheme } from "@/features/theming/hooks/use-theme";
import { cn } from "@/lib/utils";

export interface AdminPageHeaderProps {
  title: string;
  body: string;
  subline?: ReactNode;
  actions?: ReactNode;
}

export function AdminPageHeader({ title, body, subline, actions }: AdminPageHeaderProps) {
  return (
    <div className="mb-5 flex flex-col justify-between gap-4 sm:flex-row sm:items-end">
      <div className="min-w-0">
        <h1 className="text-headline-lg font-headline-lg tracking-tight text-on-surface">{title}</h1>
        <p className="mt-1 text-body-md text-on-surface-variant">{body}</p>
        {subline && <div className="mt-1">{subline}</div>}
      </div>
      {actions && <div className="shrink-0">{actions}</div>}
    </div>
  );
}

export interface AdminPageLayoutProps extends AdminPageHeaderProps {
  className?: string;
  children: ReactNode;
}

/** Shared admin page skeleton: title row, admin tab bar, then content. */
export function AdminPageLayout({ title, body, subline, actions, className, children }: AdminPageLayoutProps) {
  const theme = useTheme();
  const nav = theme?.layout.nav ?? "rail";
  return (
    <div className={cn("py-4", className)}>
      <AdminPageHeader title={title} body={body} subline={subline} actions={actions} />
      {/* Only the rail has a sidebar on desktop; every other nav role needs the pill bar visible there too. */}
      <AdminNav className={nav === "rail" ? "lg:hidden" : undefined} />
      {children}
    </div>
  );
}
