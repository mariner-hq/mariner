import type { ReactNode } from "react";
import { AdminNav } from "@/components/admin/AdminNav";
import { cn } from "@/lib/utils";

export interface AdminPageHeaderProps {
  title: string;
  body: string;
  subline?: ReactNode;
  actions?: ReactNode;
}

export function AdminPageHeader({ title, body, subline, actions }: AdminPageHeaderProps) {
  return (
    <header className="mb-8 flex flex-wrap items-end justify-between gap-4">
      <div className="min-w-0">
        <h1 className="browse-title text-on-surface">{title}</h1>
        <p className="mt-2 max-w-prose text-body-lg text-on-surface-variant">{body}</p>
        {subline && <div className="mt-1">{subline}</div>}
      </div>
      {actions && <div className="shrink-0">{actions}</div>}
    </header>
  );
}

export interface AdminPageLayoutProps extends AdminPageHeaderProps {
  className?: string;
  children: ReactNode;
}

/** Shared admin page skeleton: title row, admin tab bar, then content. */
export function AdminPageLayout({ title, body, subline, actions, className, children }: AdminPageLayoutProps) {
  return (
    <div className={cn("admin-page py-4", className)}>
      <AdminPageHeader title={title} body={body} subline={subline} actions={actions} />
      <AdminNav className="lg:hidden" />
      {children}
    </div>
  );
}
