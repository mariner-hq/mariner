import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { webhookKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type WebhookConfigResponse = components["schemas"]["WebhookConfigResponse"];
type CreateWebhookRequest = components["schemas"]["CreateWebhookRequest"];
type WebhookTestResponse = components["schemas"]["WebhookTestResponse"];

/**
 * Every event name the backend can deliver to a webhook — mirrors the
 * `EVENT_NAME` constants in `crates/core/src/events.rs`. The webhook service
 * accepts any non-empty event list, so this catalog is the UI's source of
 * valid subscriptions (the add dialog's chips).
 */
export const WEBHOOK_EVENT_CATALOG = [
  "library.scanned",
  "item.metadata_updated",
  "enrichment.progress",
  "probe.batch_progress",
  "stream.started",
  "scan.started",
  "scan.walk_progress",
  "scan.completed",
  "trickplay.generated",
  "trickplay.failed",
  "trickplay.batch_progress",
  "settings.updated",
  "session.revoked",
  "backup.created",
  "backup.restored",
  "scan_schedule.updated",
] as const;

/** All webhook configs, newest first (admin Webhooks page). */
export function useWebhooks() {
  return useQuery({
    queryKey: webhookKeys.all,
    queryFn: async () => assertOk(await client.webhooks.list.get()).items,
  });
}

/** Create a webhook config — invalidates the list so the new row appears. */
export function useCreateWebhook() {
  const queryClient = useQueryClient();
  return useMutation<WebhookConfigResponse, unknown, CreateWebhookRequest>({
    mutationFn: async (body) => assertOk(await client.webhooks.list.post(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: webhookKeys.all });
    },
  });
}

/** Delete a webhook config — invalidates the list so the row disappears. */
export function useDeleteWebhook() {
  const queryClient = useQueryClient();
  return useMutation<void, unknown, string>({
    mutationFn: async (id) => {
      const result = await client.webhooks.deleteById.delete(id);
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: webhookKeys.all });
    },
  });
}

/** Send a test delivery for one config — resolves to the delivery result. */
export function useWebhookTest() {
  return useMutation<WebhookTestResponse, unknown, string>({
    mutationFn: async (id) => assertOk(await client.webhooks.test.post(id)),
  });
}
