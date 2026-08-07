import { useEffect, useState } from "react";
import { CheckCircle2, Send } from "lucide-react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { FIELD_INPUT_CLASSES as adminInputClasses } from "@/lib/constants";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tabs } from "@/components/ui/tabs";
import { type RequestFilter } from "@/lib/constants";
import { useRequests } from "@/hooks/use-admin-settings";
import type { MockRequest } from "@/hooks/use-admin-settings";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";

/** Request inbox + the "request something" form (13). The all/pending/
 *  fulfilled filter lives in the URL (ADR-040) — deep-linkable and shareable. */
export function AdminRequestsPage() {
  const navigate = useNavigate();
  const search = useSearch({ from: "/auth-guard/shell/admin/requests" });
  // validateSearch guarantees the filter (the test harness mirrors it).
  const filter: RequestFilter = search.filter;
  const { data = [] } = useRequests();
  // Editable-draft copy of the (mock) server rows: local mutations live here
  // until the API swap routes them through the cache (ADR-038).
  const [requests, setRequests] = useState<MockRequest[]>(data);
  const [title, setTitle] = useState("");
  const [url, setUrl] = useState("");
  const [note, setNote] = useState("");
  const [sent, setSent] = useState(false);

  function onFilterChange(value: RequestFilter) {
    void navigate({ to: "/admin/requests", search: { filter: value } });
  }

  // Effect-owned "sent" flash — cleared on unmount and when it flips back.
  useEffect(() => {
    if (!sent) return;
    const timeout = window.setTimeout(() => setSent(false), 2_400);
    return () => window.clearTimeout(timeout);
  }, [sent]);

  const visible = requests.filter((request) => filter === "all" || request.status === filter);

  function send() {
    if (!title.trim()) return;
    setRequests((current) => [
      { id: `req-${Date.now()}`, title: title.trim(), url: url.trim() || undefined, note: note.trim() || undefined, status: "pending", createdAt: Math.floor(Date.now() / 1000) },
      ...current,
    ]);
    setSent(true);
    setTitle("");
    setUrl("");
    setNote("");
  }

  return (
    <AdminPageLayout title={strings.guest.inbox} body={strings.guest.requestBody}>
      <div className="grid gap-6 lg:grid-cols-2">
        <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
          <h2 className="text-headline-md font-headline-md text-on-surface">{strings.guest.requestTitle}</h2>
          <form
            className="mt-4 space-y-4"
            onSubmit={(event) => {
              event.preventDefault();
              send();
            }}
          >
            <div className="space-y-2">
              <label htmlFor="req-title" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
                {strings.guest.requestTitleField}
              </label>
              <input id="req-title" value={title} onChange={(event) => setTitle(event.target.value)} className={adminInputClasses} required />
            </div>
            <div className="space-y-2">
              <label htmlFor="req-url" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
                {strings.guest.requestUrl}
              </label>
              <input id="req-url" value={url} onChange={(event) => setUrl(event.target.value)} className={adminInputClasses} />
            </div>
            <div className="space-y-2">
              <label htmlFor="req-note" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
                {strings.guest.requestNote}
              </label>
              <textarea id="req-note" value={note} onChange={(event) => setNote(event.target.value)} rows={3} className={adminInputClasses} />
            </div>
            <Button type="submit" variant="accent" className="w-full gap-2" disabled={!title.trim()}>
              {sent ? (
                <>
                  <CheckCircle2 className="h-4 w-4" aria-hidden="true" />
                  {strings.guest.sent}
                </>
              ) : (
                <>
                  <Send className="h-4 w-4" aria-hidden="true" />
                  {strings.guest.sendRequest}
                </>
              )}
            </Button>
            {sent && <p className="text-center text-xs text-on-surface-variant">{strings.guest.sentBody}</p>}
          </form>
        </section>

        <section aria-label={strings.guest.inbox}>
          <Tabs
            value={filter}
            onValueChange={onFilterChange}
            tabs={[
              { id: "all", label: strings.guest.filterAll },
              { id: "pending", label: strings.guest.filterPending },
              { id: "fulfilled", label: strings.guest.filterFulfilled },
            ]}
          />
          <ul className="mt-4 divide-y divide-outline-variant/20">
            {visible.map((request) => (
              <li key={request.id} className="flex items-start gap-3 py-3">
                <span className="min-w-0 flex-1">
                  <span className="block font-medium text-on-surface">{request.title}</span>
                  {request.url && <span className="block truncate text-xs text-on-surface-variant">{request.url}</span>}
                  {request.note && <span className="mt-1 block text-sm text-on-surface-variant">{request.note}</span>}
                  <span className="mt-1 block text-label-md text-on-surface-variant/70">{formatRelativeTime(request.createdAt)}</span>
                </span>
                <Badge variant={request.status === "pending" ? "accent" : "muted"} className="shrink-0">
                  {request.status === "pending" ? strings.guest.filterPending : strings.guest.filterFulfilled}
                </Badge>
              </li>
            ))}
          </ul>
        </section>
      </div>
    </AdminPageLayout>
  );
}
