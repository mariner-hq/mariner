import type { ReactNode } from "react";
import { AdminNav } from "@/components/admin/AdminNav";
import { useTheme } from "@/features/theming/hooks/use-theme";
import { cn } from "@/lib/utils";

export interface AdminPageHeaderProps {
  title: string;
  body: string;
  /** Extra line rendered under the body copy (e.g. the share-links active count). */
  subline?: ReactNode;
  /** Action slot rendered at the end of the header row (e.g. "Add user"). */
  actions?: ReactNode;
}

/** Admin page header — compact title row, then the tab bar directly beneath. */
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

/** Shared admin page skeleton — title row, the admin tab bar, then the page
 *  content as one block (title → tabs → content; no hero band in between). */
export function AdminPageLayout({ title, body, subline, actions, className, children }: AdminPageLayoutProps) {
  const theme = useTheme();
  const nav = theme?.layout.nav ?? "rail";
  return (
    <div className={cn("py-4", className)}>
      <AdminPageHeader title={title} body={body} subline={subline} actions={actions} />
      {/* The rail carries the grouped admin navigation. Every other nav role
          (top/tiles/bottom) has no sidebar, so the pill bar is the only
          sub-navigation there and must stay visible on desktop too. */}
      <AdminNav className={nav === "rail" ? "lg:hidden" : undefined} />
      {children}
    </div>
  );
}
