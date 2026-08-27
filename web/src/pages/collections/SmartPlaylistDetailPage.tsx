import { useState } from "react";
import { Link, useNavigate, useParams } from "@tanstack/react-router";
import { ChevronRight, Sparkles, Trash2 } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { PosterCard } from "@/components/media/PosterCard";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import {
  useDeleteSmartPlaylist,
  useSmartPlaylist,
  useSmartPlaylistItems,
} from "@/hooks/use-smart-playlists";
import { entryId, entryPosterCard, isTvEntry } from "@/lib/library-item";
import { strings } from "@/lib/strings";

type StoredRule = { field?: string; operator?: string; value?: unknown };

/** Operator labels keyed loosely — stored rules are untyped JSON, so the
 *  lookup must tolerate an unknown operator string at runtime. */
const OPERATOR_LABELS: Record<string, string | undefined> = strings.collections.operatorLabels;

/** One stored rule clause → its muted one-line summary. Rules arrive as
 *  untyped JSON (`SmartPlaylistResponse.rules`), so each field is parsed
 *  defensively. */
function summarizeRule(rule: unknown): string {
  if (typeof rule !== "object" || rule === null) return "";
  const stored = rule as StoredRule;
  const operator =
    typeof stored.operator === "string" ? (OPERATOR_LABELS[stored.operator] ?? null) : null;
  switch (stored.field) {
    case "genre": {
      const names = Array.isArray(stored.value) ? stored.value.filter((v): v is string => typeof v === "string") : [];
      return strings.collections.ruleFieldSummary(
        strings.collections.ruleFieldLabels.genre,
        operator,
        strings.collections.ruleValues(names),
      );
    }
    case "year":
    case "rating":
      return strings.collections.ruleFieldSummary(
        strings.collections.ruleFieldLabels[stored.field],
        operator,
        String(stored.value),
      );
    case "added_within_days":
      return typeof stored.value === "number" ? strings.collections.ruleAdded(stored.value) : "";
    case "watched":
      return typeof stored.value === "boolean" ? strings.collections.ruleWatched(stored.value) : "";
    case "library_type":
      return strings.collections.ruleFieldSummary(
        strings.collections.ruleFieldLabels.library_type,
        operator,
        String(stored.value),
      );
    case "title":
      return typeof stored.value === "string" ? strings.collections.ruleTitle(stored.value) : "";
    default:
      return "";
  }
}

function summarizeRules(rules: unknown): string {
  if (!Array.isArray(rules)) return strings.collections.matchesEverything;
  const parts = rules.map(summarizeRule).filter((part) => part.length > 0);
  if (parts.length === 0) return strings.collections.matchesEverything;
  return strings.collections.ruleSummary(parts);
}

/** Smart playlist detail — name, auto-updating badge, rule summary, and the
 *  evaluated grid (08, P8.5). */
export function SmartPlaylistDetailPage() {
  const { id } = useParams({ from: "/auth-guard/shell/smart-playlists/$id" });
  const navigate = useNavigate();
  const { data: playlist, isPending } = useSmartPlaylist(id);
  const { items, total, hasMore, loadMore, isLoading, isFetching, isError, refetch } = useSmartPlaylistItems(id);
  const deletePlaylist = useDeleteSmartPlaylist();
  const [deleteOpen, setDeleteOpen] = useState(false);

  // The ambient backdrop echoes the first matching item with art.
  usePosterDefault(items.map(entryPosterCard).find((item) => item.poster_url)?.poster_url ?? null);

  if (isPending || isLoading) {
    return (
      <div className="py-4">
        <div className="mb-8 h-10 w-56 animate-pulse rounded bg-surface-container-high" />
        <PosterGridSkeleton count={10} className="mt-0" />
      </div>
    );
  }

  if (!playlist) {
    return <EmptyState title={strings.detail.notFound} body={strings.detail.notFoundBody} />;
  }

  async function confirmDelete() {
    try {
      await deletePlaylist.mutateAsync(id);
      void navigate({ to: "/collections" });
    } catch {
      // deletePlaylist.isPending re-enables the confirm button on failure.
    }
  }

  return (
    <div className="py-4">
      <nav className="flex items-center gap-1.5 text-label-md text-on-surface-variant">
        <Link to="/collections" className="transition-colors hover:text-on-surface">
          {strings.collections.breadcrumb}
        </Link>
        <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
        <span className="text-on-surface">{playlist.name}</span>
      </nav>

      <div className="mb-8 mt-4 flex items-start justify-between gap-4 border-b border-outline-variant/30 pb-4">
        <div>
          <h1 className="flex flex-wrap items-center gap-3 text-display-hero font-display-hero tracking-tight text-on-surface">
            {playlist.name}
            <Badge variant="accent" className="w-fit" title={strings.collections.autoUpdatingTooltip}>
              <Sparkles className="h-3 w-3" aria-hidden="true" />
              {strings.collections.autoUpdating}
            </Badge>
          </h1>
          <p className="mt-2 text-body-md text-on-surface-variant">{summarizeRules(playlist.rules)}</p>
          <p className="mt-1 text-numeral-data text-on-surface-variant">{strings.library.items(total)}</p>
        </div>
        <Button variant="outline" size="sm" className="shrink-0 gap-2" onClick={() => setDeleteOpen(true)}>
          <Trash2 className="h-4 w-4" aria-hidden="true" />
          {strings.collections.deletePlaylist}
        </Button>
      </div>

      {isError && (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      )}

      {!isError && items.length === 0 && (
        <EmptyState title={strings.collections.noMatchesTitle} />
      )}

      {!isError && items.length > 0 && (
        <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
          {items.map((entry) => {
            const isShow = isTvEntry(entry);
            return (
              <PosterCard
                key={entryId(entry)}
                item={entryPosterCard(entry)}
                onClick={() =>
                  void navigate({
                    to: isShow ? "/show/$id" : "/item/$id",
                    params: { id: entryId(entry) },
                  })
                }
              />
            );
          })}
        </div>
      )}

      {hasMore && (
        <div className="mt-8 flex justify-center">
          <LoadMoreButton loading={isFetching} onLoadMore={loadMore} />
        </div>
      )}

      <Dialog
        open={deleteOpen}
        onOpenChange={setDeleteOpen}
        title={strings.collections.deletePlaylistTitle}
        description={strings.collections.deletePlaylistBody}
      >
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={() => setDeleteOpen(false)}>
            {strings.common.cancel}
          </Button>
          <Button variant="destructive" onClick={() => void confirmDelete()} disabled={deletePlaylist.isPending}>
            {deletePlaylist.isPending ? strings.collections.deleting : strings.collections.deletePlaylist}
          </Button>
        </div>
      </Dialog>
    </div>
  );
}
