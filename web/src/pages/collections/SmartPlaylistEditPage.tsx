import { useParams } from "@tanstack/react-router";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { EmptyState } from "@/components/ui/EmptyState";
import { useSmartPlaylist } from "@/hooks/use-smart-playlists";
import { strings } from "@/lib/strings";
import { SmartPlaylistBuilderPage } from "./SmartPlaylistBuilderPage";
import { isEditableFilterNode } from "./smart-playlist-rules";

/** Edit an existing smart playlist by reusing the builder in edit mode. The
 *  playlist loads first so the builder can hydrate its name, rules, and sort. */
export function SmartPlaylistEditPage() {
  const { id } = useParams({ from: "/auth-guard/shell/smart-playlists/$id/edit" });
  const { data: playlist, isPending } = useSmartPlaylist(id);

  if (isPending) {
    return (
      <div className="mx-auto max-w-3xl py-4">
        <div className="mb-8 h-10 w-64 animate-pulse rounded bg-surface-container-high" />
        <PosterGridSkeleton count={6} className="mt-0" />
      </div>
    );
  }

  if (!playlist) {
    return <EmptyState title={strings.detail.notFound} body={strings.detail.notFoundBody} />;
  }

  if (!isEditableFilterNode(playlist.rules)) {
    return (
      <EmptyState
        title={strings.collections.notEditableTitle}
        body={strings.collections.notEditableBody}
      />
    );
  }

  return <SmartPlaylistBuilderPage playlist={playlist} />;
}
