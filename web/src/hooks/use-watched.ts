import { useMutation, useMutationState, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { useToast } from "@/components/ui/use-toast";
import { useProtectedViewer } from "@/hooks/use-auth";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { acceptPlayback } from "@/lib/playback-cache";
import { mutationId, validSnapshot } from "@/lib/playback-sync";
import { authKeys, itemKeys } from "@/lib/query-keys";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type Snapshot = components["schemas"]["PlaybackSyncResponse"];
type Command = {
  intent: "watched" | "reset";
  expected_viewer: string;
  mutation_id: string;
  base_revision: number;
};

class Unconfirmed extends Error {
  constructor(readonly command: Command, readonly needsRead: boolean, readonly owns: () => boolean) {
    super("Unconfirmed watched change");
  }
}

function matches(command: Command, result: Snapshot) {
  return result.revision === command.base_revision + 1 &&
    (command.intent === "reset" ? result.state === null : result.state?.completed === true);
}

/** The query and mutation cache own the controller across menu unmounts.
 * Detail snapshots are read-only and never register a playback launch. */
export function useWatched(itemId: string, detail?: Snapshot | null) {
  const cache = useQueryClient();
  const toast = useToast();
  const viewer = useProtectedViewer();
  const queryKey = itemKeys.playback(itemId, viewer);
  const mutationKey = itemKeys.watchedChange(itemId, viewer);
  const sync = client.playback.items.playback_sync;
  const seed = detail?.outcome === "current" && validSnapshot(detail, viewer, itemId) ? detail : undefined;
  const read = async (signal?: AbortSignal) => {
    const current = assertOk(await sync.get(itemId, { signal }));
    if (!validSnapshot(current, viewer, itemId) || current.outcome !== "current") {
      throw new Error("Invalid playback status");
    }
    return current;
  };
  const status = useQuery({
    queryKey,
    enabled: Boolean(viewer) && detail === undefined,
    initialData: seed,
    retry: false,
    queryFn: async ({ signal }) => {
      const current = await read(signal);
      const known = cache.getQueryData<Snapshot>(queryKey);
      return known && known.revision > current.revision ? known : current;
    },
  });
  useEffect(() => {
    if (seed && (!status.data || seed.revision > status.data.revision)) {
      acceptPlayback(cache, itemId, seed);
    }
  }, [cache, itemId, seed, status.data]);

  const filters = { mutationKey, exact: true };
  const last = useMutationState({
    filters,
    select: mutation => mutation.state,
  }).at(-1);
  const current = status.data;
  const uncertain = last?.error instanceof Unconfirmed && last.error.owns() &&
    last.error.command.base_revision === current?.revision ? last.error : undefined;
  const change = useMutation({
    mutationKey,
    retry: false,
    networkMode: "always",
    mutationFn: async ({ command, owns, checkOnly }: { command: Command; owns: () => boolean; checkOnly: boolean }) => {
      if (!owns()) return;
      if (!checkOnly) {
        const reply = await sync.put(itemId, command).catch(() => undefined);
        if (!owns()) return;
        if (reply && reply.response.status >= 400 && reply.response.status < 500 && reply.response.status !== 408) {
          throw new Error("Watched change rejected");
        }
        const result = reply?.data;
        if (reply?.response.ok && result && validSnapshot(result, viewer, itemId)) {
          if (result.outcome === "conflict") {
            acceptPlayback(cache, itemId, result);
            throw new Error("Playback status changed");
          }
          if (["applied", "duplicate"].includes(result.outcome) && matches(command, result)) return result;
        }
      }

      // Transport failures can arrive after commit. A failed read only
      // permits another read. Resending always needs a separate user action.
      const observed = await read().catch(() => undefined);
      if (!owns()) return;
      if (!observed || observed.revision < command.base_revision) throw new Unconfirmed(command, true, owns);
      if (matches(command, observed)) return observed;
      if (observed.revision === command.base_revision) throw new Unconfirmed(command, false, owns);
      acceptPlayback(cache, itemId, observed);
      throw new Error("Playback status changed");
    },
    onSuccess: (result, { owns }) => {
      if (result && owns() && acceptPlayback(cache, itemId, result)) {
        toast.show(result.state?.completed ? strings.itemActions.watched : strings.itemActions.unwatched);
      }
    },
    onError: (error, { owns }) => {
      if (owns()) toast.show(error instanceof Unconfirmed ? strings.player.syncFailed : strings.itemActions.watchedFailed);
    },
  });
  const retryRead = status.isError || (detail !== undefined && !seed && !current);
  return {
    current,
    pending: last?.status === "pending" || (retryRead && status.isFetching),
    retry: retryRead || Boolean(uncertain),
    select: () => {
      if (!viewer || cache.isMutating(filters)) return;
      if (retryRead) {
        void status.refetch();
        return;
      }
      const owner = cache.getQueryCache().find({ queryKey });
      const owns = () => owner !== undefined && owner === cache.getQueryCache().find({ queryKey }) &&
        cache.getQueryData<components["schemas"]["UserResponse"]>(authKeys.me)?.id === viewer;
      if (!current || !owns() || cache.getQueryData<Snapshot>(queryKey)?.revision !== current.revision) return;
      change.mutate({
        command: uncertain?.command ?? {
          intent: current.state?.completed ? "reset" : "watched", expected_viewer: viewer,
          mutation_id: mutationId(), base_revision: current.revision,
        },
        owns, checkOnly: uncertain?.needsRead ?? false,
      });
    },
  };
}
