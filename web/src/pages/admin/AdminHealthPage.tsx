import { useState } from "react";
import { Check, CircleCheck, HeartPulse, TriangleAlert } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { useHealthReport } from "@/hooks/use-admin-settings";
import type { HealthIssue } from "@/hooks/use-admin-settings";
import { strings } from "@/lib/strings";

/** Media health check — missing/corrupt files surfaced plainly (12). */
export function AdminHealthPage() {
  const { data = [] } = useHealthReport();
  // Editable-draft copy of the (mock) server rows: local dismiss edits live
  // here until the API swap routes them through the cache (ADR-038).
  const [issues, setIssues] = useState<HealthIssue[]>(data);
  const [checked, setChecked] = useState(false);

  return (
    <AdminPageLayout
      title={strings.settings.healthTitle}
      body={strings.settings.healthBody}
      actions={
        <Button variant="accent" onClick={() => setChecked(true)}>
          {strings.settings.runCheck}
        </Button>
      }
    >
      {!checked ? (
        <EmptyState className="min-h-0" title={strings.settings.healthTitle} body={strings.settings.healthBody} />
      ) : issues.length === 0 ? (
        <EmptyState className="min-h-0" title={strings.settings.healthy} body={strings.settings.healthBody} />
      ) : (
        <div className="max-w-2xl space-y-4">
          <p className="flex items-center gap-2 text-sm text-on-surface-variant">
            <HeartPulse className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />
            {strings.settings.issues(issues.length)}
          </p>
          {issues.map((issue) => (
            <div key={issue.id} className="flex items-start gap-3 rounded-xl border border-outline-variant/30 bg-surface-container p-4">
              {issue.severity === "error" ? (
                <TriangleAlert className="mt-0.5 h-5 w-5 shrink-0 text-error" aria-hidden="true" />
              ) : (
                <CircleCheck className="mt-0.5 h-5 w-5 shrink-0 text-tertiary" aria-hidden="true" />
              )}
              <div className="min-w-0 flex-1">
                <p className="flex items-center gap-2 font-medium text-on-surface">
                  {issue.title}
                  <Badge variant={issue.severity === "error" ? "destructive" : "muted"}>{issue.severity}</Badge>
                </p>
                <p className="mt-1 text-sm text-on-surface-variant">{issue.detail}</p>
              </div>
            </div>
          ))}
          <Button variant="outline" className="gap-2" onClick={() => setIssues([])}>
            <Check className="h-4 w-4" aria-hidden="true" />
            {strings.settings.dismissIssues}
          </Button>
        </div>
      )}
    </AdminPageLayout>
  );
}
