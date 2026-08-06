import type { ReactNode } from "react";
import { AdminNav } from "@/components/admin/admin-nav";
import { cn } from "@/lib/utils";

export interface AdminPageHeaderProps {
  title: string;
  body: string;
  /** Extra line rendered under the body copy (e.g. the share-links active count). */
  subline?: ReactNode;
  /** Action slot rendered at the end of the header row (e.g. "Add user"). */
  actions?: ReactNode;
}

/** Admin page header — display title, body copy, optional subline and actions. */
export function AdminPageHeader({ title, body, subline, actions }: AdminPageHeaderProps) {
  return (
    <div className="mb-8 flex flex-col justify-between gap-4 border-b border-outline-variant/30 pb-4 sm:flex-row sm:items-end">
      <div>
        <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{title}</h1>
        <p className="mt-2 text-body-md text-on-surface-variant">{body}</p>
        {subline && <div className="mt-1">{subline}</div>}
      </div>
      {actions && <div>{actions}</div>}
    </div>
  );
}

export interface AdminPageLayoutProps extends AdminPageHeaderProps {
  className?: string;
  children: ReactNode;
}

/** Shared admin page skeleton — wrapper, header, sub-nav, then page content. */
export function AdminPageLayout({ title, body, subline, actions, className, children }: AdminPageLayoutProps) {
  return (
    <div className={cn("py-4", className)}>
      <AdminPageHeader title={title} body={body} subline={subline} actions={actions} />
      <AdminNav />
      {children}
    </div>
  );
}
