import { useState } from "react";
import { Loader2, Plus, Send, Trash2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import {
  WEBHOOK_EVENT_CATALOG,
  useCreateWebhook,
  useDeleteWebhook,
  useWebhookTest,
  useWebhooks,
} from "@/hooks/use-webhooks";
import { isApiError } from "@/lib/api";
import { eventLabel } from "@/lib/events";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import type { components } from "@/types/api";

type WebhookConfigResponse = components["schemas"]["WebhookConfigResponse"];
type TestOutcome = "delivered" | "failed";
type TestResult = { outcome: TestOutcome; reason?: string };

/** Webhook destinations for domain events — live configs, create/delete/test
 *  routed through the API (MAR-048). */
export function AdminWebhooksPage() {
  const { data: webhooks = [], isPending, isError, refetch } = useWebhooks();
  const createWebhook = useCreateWebhook();
  const deleteWebhook = useDeleteWebhook();
  const testWebhook = useWebhookTest();

  const [open, setOpen] = useState(false);
  const [url, setUrl] = useState("");
  const [selectedEvents, setSelectedEvents] = useState<string[]>([]);
  const [deleteTarget, setDeleteTarget] = useState<WebhookConfigResponse | null>(null);
  const [testingId, setTestingId] = useState<string | null>(null);
  const [testResults, setTestResults] = useState<Record<string, TestResult | undefined>>({});
  const [mutationError, setMutationError] = useState<string | null>(null);

  // Fresh form whenever the Add button is clicked — a dismissed draft must
  // not stick. The reset lives in the click handler, not an [open]-driven
  // effect (ADR-043: user intent belongs in event handlers).
  function openAddDialog() {
    setUrl("");
    setSelectedEvents([]);
    setOpen(true);
  }

  function toggleEvent(event: string) {
    setSelectedEvents((current) =>
      current.includes(event) ? current.filter((entry) => entry !== event) : [...current, event],
    );
  }

  function submitWebhook() {
    const trimmed = url.trim();
    if (!trimmed || selectedEvents.length === 0) return;
    setMutationError(null);
    createWebhook.mutate(
      { url: trimmed, event_types: selectedEvents },
      {
        onSuccess: () => setOpen(false),
        onError: (err) => setMutationError(isApiError(err) ? err.message : strings.common.unknownError),
      },
    );
  }

  function runTest(id: string) {
    setTestingId(id);
    testWebhook.mutate(id, {
      onSuccess: (result) =>
        setTestResults((current) => ({
          ...current,
          [id]: result.delivered
            ? { outcome: "delivered" }
            : { outcome: "failed", reason: result.reason ?? undefined },
        })),
      onError: () => setTestResults((current) => ({ ...current, [id]: { outcome: "failed" } })),
      onSettled: () => setTestingId(null),
    });
  }

  function confirmDelete() {
    if (!deleteTarget) return;
    setMutationError(null);
    deleteWebhook.mutate(deleteTarget.id, {
      onSuccess: () => setDeleteTarget(null),
      onError: (err) => setMutationError(isApiError(err) ? err.message : strings.common.unknownError),
    });
  }

  return (
    <AdminPageLayout
      title={strings.admin.webhooks.title}
      body={strings.settings.webhooksBody}
      actions={
        <Button variant="accent" className="gap-2" onClick={openAddDialog}>
          <Plus className="h-4 w-4" aria-hidden="true" />
          {strings.admin.webhooks.add}
        </Button>
      }
    >
      {isPending ? (
        <PageSkeleton shape="table" />
      ) : isError ? (
        <ErrorState
          className="min-h-0"
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : webhooks.length === 0 ? (
        <EmptyState title={strings.admin.webhooks.empty} body={strings.admin.webhooks.emptyBody} />
      ) : (
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>{strings.settings.url}</TableHead>
              <TableHead>{strings.admin.webhooks.events}</TableHead>
              <TableHead>{strings.admin.webhooks.test}</TableHead>
              <TableHead className="text-right">{strings.settings.delete}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {webhooks.map((webhook) => {
              const outcome = testResults[webhook.id];
              const testing = testingId === webhook.id;
              return (
                <TableRow key={webhook.id}>
                  <TableCell className="max-w-60">
                    <span className="block truncate font-medium">{webhook.url}</span>
                    <span className="block text-xs text-on-surface-variant">{formatRelativeTime(webhook.created_at)}</span>
                  </TableCell>
                  <TableCell>
                    <div className="flex flex-wrap gap-1">
                      {webhook.event_types.map((event) => (
                        <Badge key={event} variant="muted" title={event}>
                          {eventLabel(event)}
                        </Badge>
                      ))}
                    </div>
                  </TableCell>
                  <TableCell>
                    <div className="flex items-center gap-2">
                      <Button variant="outline" size="sm" className="gap-1.5" disabled={testing} onClick={() => runTest(webhook.id)}>
                        {testing ? (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
                        ) : (
                          <Send className="h-3.5 w-3.5" aria-hidden="true" />
                        )}
                        {testing ? strings.admin.webhooks.testing : strings.admin.webhooks.test}
                      </Button>
                      {outcome?.outcome === "delivered" && <Badge variant="accent">{strings.admin.webhooks.delivered}</Badge>}
                      {outcome?.outcome === "failed" && <Badge variant="destructive">{strings.admin.webhooks.deliveryFailed}</Badge>}
                      {outcome?.outcome === "failed" && outcome.reason && (
                        <span className="max-w-48 truncate text-xs text-on-surface-variant" title={outcome.reason}>
                          {outcome.reason}
                        </span>
                      )}
                    </div>
                  </TableCell>
                  <TableCell className="text-right">
                    <button
                      type="button"
                      aria-label={strings.admin.webhooks.deleteLabel(webhook.url)}
                      onClick={() => setDeleteTarget(webhook)}
                      className="rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-error"
                    >
                      <Trash2 className="h-4 w-4" />
                    </button>
                  </TableCell>
                </TableRow>
              );
            })}
          </TableBody>
        </Table>
      )}

      <Dialog open={open} onOpenChange={setOpen} title={strings.admin.webhooks.add} description={strings.settings.webhooksBody}>
        <form
          className="space-y-4"
          onSubmit={(event) => {
            event.preventDefault();
            submitWebhook();
          }}
        >
          <div className="space-y-2">
            <Label htmlFor="webhook-url">{strings.settings.url}</Label>
            <Input
              id="webhook-url"
              type="url"
              value={url}
              onChange={(event) => setUrl(event.target.value)}
              placeholder={strings.settings.webhookUrlPlaceholder}
              required
            />
          </div>
          <fieldset className="space-y-2">
            <legend className="text-sm font-medium text-on-surface">{strings.admin.webhooks.events}</legend>
            <div className="flex flex-wrap gap-1.5">
              {WEBHOOK_EVENT_CATALOG.map((event) => {
                const selected = selectedEvents.includes(event);
                return (
                  <button
                    key={event}
                    type="button"
                    aria-pressed={selected}
                    onClick={() => toggleEvent(event)}
                    className={cn(
                      "rounded-full border px-2.5 py-1 text-xs font-medium tracking-wide transition-colors",
                      selected
                        ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                        : "border-outline-variant text-on-surface-variant hover:bg-surface-container",
                    )}
                  >
                    {eventLabel(event)}
                  </button>
                );
              })}
            </div>
          </fieldset>
          <Button type="submit" variant="accent" className="w-full" disabled={!url.trim() || selectedEvents.length === 0 || createWebhook.isPending}>
            {createWebhook.isPending ? strings.admin.webhooks.creating : strings.admin.webhooks.add}
          </Button>
          {mutationError && (
            <p role="alert" className="text-sm text-error">
              {mutationError}
            </p>
          )}
        </form>
      </Dialog>

      <Dialog
        open={deleteTarget !== null}
        onOpenChange={() => setDeleteTarget(null)}
        title={strings.admin.webhooks.deleteTitle}
        description={strings.admin.webhooks.deleteBody}
      >
        <div className="flex justify-end gap-2">
          <Button variant="outline" onClick={() => setDeleteTarget(null)}>
            {strings.common.cancel}
          </Button>
          <Button variant="destructive" onClick={confirmDelete} disabled={deleteWebhook.isPending}>
            {strings.settings.delete}
          </Button>
        </div>
      </Dialog>
    </AdminPageLayout>
  );
}
