import { useEffect, useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { useWebhooks } from "@/hooks/use-admin-settings";
import type { MockWebhook } from "@/hooks/use-admin-settings";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";

/** Webhook destinations for domain events (12 webhooks manager). */
export function AdminWebhooksPage() {
  const { data = [] } = useWebhooks();
  // Editable-draft copy of the (mock) server rows: local add/delete edits
  // live here until the API swap routes them through the cache (ADR-038).
  const [webhooks, setWebhooks] = useState<MockWebhook[]>(data);
  const [open, setOpen] = useState(false);
  const [url, setUrl] = useState("");
  const [enabled, setEnabled] = useState(true);

  // Fresh form whenever the dialog opens — a dismissed draft must not stick.
  useEffect(() => {
    if (open) {
      setUrl("");
      setEnabled(true);
    }
  }, [open]);

  function addWebhook() {
    if (!url.trim()) return;
    const webhook: MockWebhook = {
      id: `wh-${Date.now()}`,
      url: url.trim(),
      eventTypes: ["library.scanned", "stream.started"],
      enabled,
      createdAt: Math.floor(Date.now() / 1000),
    };
    setWebhooks((current) => [webhook, ...current]);
    setUrl("");
    setEnabled(true);
    setOpen(false);
  }

  return (
    <AdminPageLayout
      title={strings.settings.webhooksTitle}
      body={strings.settings.webhooksBody}
      actions={
        <Button variant="accent" onClick={() => setOpen(true)} className="gap-2">
          <Plus className="h-4 w-4" aria-hidden="true" />
          {strings.settings.addWebhook}
        </Button>
      }
    >
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>{strings.settings.url}</TableHead>
            <TableHead>{strings.settings.events}</TableHead>
            <TableHead>{strings.settings.enabled}</TableHead>
            <TableHead className="text-right">{strings.settings.delete}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {webhooks.map((webhook) => (
            <TableRow key={webhook.id}>
              <TableCell className="max-w-60">
                <span className="block truncate font-medium">{webhook.url}</span>
                <span className="block text-xs text-on-surface-variant">{formatRelativeTime(webhook.createdAt)}</span>
              </TableCell>
              <TableCell>
                <div className="flex flex-wrap gap-1">
                  {webhook.eventTypes.map((event) => (
                    <Badge key={event} variant="muted">
                      {event}
                    </Badge>
                  ))}
                </div>
              </TableCell>
              <TableCell>
                <Switch
                  checked={webhook.enabled}
                  onCheckedChange={(value) =>
                    setWebhooks((current) => current.map((entry) => (entry.id === webhook.id ? { ...entry, enabled: value } : entry)))
                  }
                  label={webhook.url}
                />
              </TableCell>
              <TableCell className="text-right">
                <button
                  type="button"
                  aria-label={`${strings.settings.delete} ${webhook.url}`}
                  onClick={() => setWebhooks((current) => current.filter((entry) => entry.id !== webhook.id))}
                  className="rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-error"
                >
                  <Trash2 className="h-4 w-4" />
                </button>
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>

      <Dialog open={open} onOpenChange={setOpen} title={strings.settings.addWebhook}>
        <form
          className="space-y-4"
          onSubmit={(event) => {
            event.preventDefault();
            addWebhook();
          }}
        >
          <div className="space-y-2">
            <Label htmlFor="webhook-url">{strings.settings.url}</Label>
            <Input id="webhook-url" type="url" value={url} onChange={(event) => setUrl(event.target.value)} placeholder={strings.settings.webhookUrlPlaceholder} required />
          </div>
          <div className="flex items-center justify-between">
            <span className="text-sm font-medium text-on-surface">{strings.settings.enabled}</span>
            <Switch checked={enabled} onCheckedChange={setEnabled} label={strings.settings.enabled} />
          </div>
          <Button type="submit" variant="accent" className="w-full" disabled={!url.trim()}>
            {strings.settings.addWebhook}
          </Button>
        </form>
      </Dialog>
    </AdminPageLayout>
  );
}
