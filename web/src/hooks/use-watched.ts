import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useToast } from "@/components/ui/use-toast";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { acceptPlayback } from "@/lib/playback-cache";
import { mutationId, validSnapshot } from "@/lib/playback-sync";
import { itemKeys } from "@/lib/query-keys";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type Snapshot = components["schemas"]["PlaybackSyncResponse"];

/** Mounted on details or inside an open menu only. Read without registering
 * a launch: inspecting a title must never take playback from another device. */
export function useWatched(itemId: string) {
  const cache = useQueryClient();
  const toast = useToast();
  const queryKey = itemKeys.playback(itemId);
  const sync = client.playback.items.playback_sync;
  const status = useQuery({
    queryKey,
    queryFn: async ({ signal }) => {
      const current = assertOk(await sync.get(itemId, { signal }));
      if (!validSnapshot(current, current.viewer_id, itemId) || current.outcome !== "current") {
        throw new Error("Invalid playback status");
      }
      return current;
    },
  });
  const change = useMutation({
    retry: false,
    mutationFn: async ({ id, before }: { id: string; before: Snapshot }) => {
      const intent = before.state?.completed ? "reset" : "watched";
      const { data: result, response } = await sync.put(id, {
        intent, expected_viewer: before.viewer_id, base_revision: before.revision, mutation_id: mutationId(),
      });
      if (!response.ok || !result || !validSnapshot(result, before.viewer_id, id) ||
          !["applied", "duplicate"].includes(result.outcome) || result.revision !== before.revision + 1 ||
          (intent === "reset" ? result.state !== null : !result.state?.completed)) {
        throw new Error("Playback status changed");
      }
      return result;
    },
    onSuccess: (result, { id }) => {
      // Account changes clear this cache, including in-flight menu actions.
      if (cache.getQueryData<Snapshot>(itemKeys.playback(id))?.viewer_id === result.viewer_id) {
        acceptPlayback(cache, id, result);
        toast.show(result.state?.completed ? strings.itemActions.watched : strings.itemActions.unwatched);
      }
    },
    onError: (_error, { id, before }) => {
      if (cache.getQueryData<Snapshot>(itemKeys.playback(id))?.viewer_id !== before.viewer_id) return;
      toast.show(strings.itemActions.watchedFailed);
      void cache.invalidateQueries({ queryKey: itemKeys.playback(id) });
    },
  });
  return {
    status,
    pending: change.isPending && change.variables.id === itemId,
    toggle: (before: Snapshot) => change.mutate({ id: itemId, before }),
  };
}
