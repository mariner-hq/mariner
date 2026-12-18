import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { webhookKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type WebhookConfigResponse = components["schemas"]["WebhookConfigResponse"];
type CreateWebhookRequest = components["schemas"]["CreateWebhookRequest"];
type WebhookTestResponse = components["schemas"]["WebhookTestResponse"];

/**
 * Every event name the backend can deliver to a webhook — mirrors the `EVENT_NAME` constants in
 * `crates/core/src/events.rs`. The service accepts any non-empty list, so this catalog is the UI's
 * source of valid subscriptions.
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
  "scan.cancelled",
  "trickplay.generated",
  "trickplay.failed",
  "trickplay.batch_progress",
  "settings.updated",
  "session.revoked",
  "backup.created",
  "backup.restored",
  "scan_schedule.updated",
] as const;

export function useWebhooks() {
  return useQuery({
    queryKey: webhookKeys.all,
    queryFn: async () => assertOk(await client.webhooks.list.get()).items,
  });
}

export function useCreateWebhook() {
  const queryClient = useQueryClient();
  return useMutation<WebhookConfigResponse, unknown, CreateWebhookRequest>({
    mutationFn: async (body) => assertOk(await client.webhooks.list.post(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: webhookKeys.all });
    },
  });
}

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

export function useWebhookTest() {
  return useMutation<WebhookTestResponse, unknown, string>({
    mutationFn: async (id) => assertOk(await client.webhooks.test.post(id)),
  });
}
