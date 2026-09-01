import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { useMarkers } from "@/features/player/hooks/use-player-data";
import { useCurrentUser } from "@/hooks/use-auth";
import { client } from "@/lib/client";
import { playerKeys } from "@/lib/query-keys";
import { strings } from "@/lib/strings";

/** One marker kind's draft fields — typed but not yet saved (seconds, as text). */
type SegmentDrafts = { start: string; end: string };
/** The four draft inputs live in one state object keyed by kind. */
type MarkerDrafts = { intro: SegmentDrafts; credits: SegmentDrafts };

function emptyDrafts(): MarkerDrafts {
  return { intro: { start: "", end: "" }, credits: { start: "", end: "" } };
}

/**
 * Admin-only "Skip markers" editor on the item detail page (MAR-045): set or
 * clear the manual intro/credits overrides. Clearing is non-destructive — it
 * removes the manual layer only, restoring the automatic (embedded/detected)
 * markers (D-2). This is the one-click correction path for a wrong or missing
 * detection.
 */
export function SkipMarkersSection({ itemId }: { itemId: string }) {
  // Hooks run unconditionally (rules-of-hooks): the admin gate is a render
  // decision, not a hook decision.
  const { data: user } = useCurrentUser();
  // The markers query itself is admin-gated: reading it spawns whole-season
  // background analysis server-side (D-10), so a non-admin item-page visitor
  // must never trigger the fetch.
  const isAdmin = user?.is_admin ?? false;
  const { data: markers } = useMarkers(itemId, isAdmin);
  const queryClient = useQueryClient();
  const [drafts, setDrafts] = useState<MarkerDrafts>(emptyDrafts);

  const save = useMutation({
    mutationFn: async (body: { intro?: { start_seconds: number; end_seconds: number } | null; credits?: { start_seconds: number; end_seconds: number } | null }) => {
      await client.items.markers.put(itemId, body);
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: playerKeys.markers(itemId) });
    },
  });

  if (!isAdmin) return null;

  const intro = markers?.markers.find((m) => m.kind === "intro");
  const credits = markers?.markers.find((m) => m.kind === "credits");

  const setDraft = (kind: "intro" | "credits", field: "start" | "end", value: string) =>
    setDrafts((d) => ({ ...d, [kind]: { ...d[kind], [field]: value } }));

  const applyIntro = () => {
    const start = Number(drafts.intro.start);
    const end = Number(drafts.intro.end);
    if (Number.isFinite(start) && Number.isFinite(end)) {
      save.mutate({ intro: { start_seconds: start, end_seconds: end } });
    }
  };
  const applyCredits = () => {
    const start = Number(drafts.credits.start);
    const end = Number(drafts.credits.end);
    if (Number.isFinite(start) && Number.isFinite(end)) {
      save.mutate({ credits: { start_seconds: start, end_seconds: end } });
    }
  };

  const clearIntro = () => save.mutate({ intro: null });
  const clearCredits = () => save.mutate({ credits: null });

  return (
    <section className="rounded-lg border border-outline-variant bg-surface-container-low p-4">
      <h2 className="text-headline-md font-headline-md text-on-surface">{strings.detail.skipMarkers}</h2>
      <p className="mt-1 text-body-sm text-on-surface-variant">{strings.detail.skipMarkersHint}</p>

      <div className="mt-4 grid gap-4 sm:grid-cols-2">
        <div className="space-y-2">
          <h3 className="text-label-md text-on-surface">{strings.detail.skipMarkersIntro}</h3>
          <div className="flex items-center gap-2">
            <Input
              aria-label="Intro start (seconds)"
              type="number"
              min={0}
              value={drafts.intro.start}
              placeholder={intro ? String(intro.start_seconds) : "start"}
              onChange={(e) => setDraft("intro", "start", e.target.value)}
              className="w-24"
            />
            <span aria-hidden>→</span>
            <Input
              aria-label="Intro end (seconds)"
              type="number"
              min={0}
              value={drafts.intro.end}
              placeholder={intro ? String(intro.end_seconds ?? "") : "end"}
              onChange={(e) => setDraft("intro", "end", e.target.value)}
              className="w-24"
            />
          </div>
          <div className="flex gap-2">
            <Button variant="accent" size="sm" onClick={applyIntro} disabled={save.isPending}>
              {strings.detail.save}
            </Button>
            <Button variant="outline" size="sm" onClick={clearIntro} disabled={save.isPending}>
              {strings.detail.clear}
            </Button>
          </div>
        </div>

        <div className="space-y-2">
          <h3 className="text-label-md text-on-surface">{strings.detail.skipMarkersCredits}</h3>
          <div className="flex items-center gap-2">
            <Input
              aria-label="Credits start (seconds)"
              type="number"
              min={0}
              value={drafts.credits.start}
              placeholder={credits ? String(credits.start_seconds) : "start"}
              onChange={(e) => setDraft("credits", "start", e.target.value)}
              className="w-24"
            />
            <span aria-hidden>→</span>
            <Input
              aria-label="Credits end (seconds)"
              type="number"
              min={0}
              value={drafts.credits.end}
              placeholder={credits ? String(credits.end_seconds ?? "") : "end"}
              onChange={(e) => setDraft("credits", "end", e.target.value)}
              className="w-24"
            />
          </div>
          <div className="flex gap-2">
            <Button variant="accent" size="sm" onClick={applyCredits} disabled={save.isPending}>
              {strings.detail.save}
            </Button>
            <Button variant="outline" size="sm" onClick={clearCredits} disabled={save.isPending}>
              {strings.detail.clear}
            </Button>
          </div>
        </div>
      </div>

      {save.isError && (
        <p className="mt-3 text-body-sm text-error" role="alert">
          {strings.detail.skipMarkersFailed}
        </p>
      )}
    </section>
  );
}
