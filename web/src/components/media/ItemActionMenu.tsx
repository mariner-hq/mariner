import { Download, FolderPlus, Heart, Play, Share2 } from "lucide-react";
import { DropdownMenuItem } from "@/components/ui/DropdownMenu";
import { WatchedAction } from "@/components/media/WatchedAction";
import type { components } from "@/types/api";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

type ItemSummaryResponse = components["schemas"]["ItemSummaryResponse"];

export interface ItemActionMenuProps {
  /** Undefined for whole-show cards, which hide play/download (no single
   *  playable file) and only offer container actions. */
  item?: ItemSummaryResponse;
  isShow?: boolean;
  canMarkWatched?: boolean;
  onPlay?: () => void;
  onToggleFavorite?: () => void;
  onAddToCollection?: () => void;
  onDownload?: () => void;
  onShare?: () => void;
}

export function ItemActionMenu({ item, isShow, canMarkWatched, onPlay, onToggleFavorite, onAddToCollection, onDownload, onShare }: ItemActionMenuProps) {
  const favorited = item?.favorited ?? false;
  return (
    <>
      {!isShow && onPlay && (
        <DropdownMenuItem onSelect={onPlay}>
          <Play className="h-4 w-4" aria-hidden="true" />
          {strings.itemActions.play}
        </DropdownMenuItem>
      )}
      {canMarkWatched && item && !isShow && <WatchedAction itemId={item.id} menu />}
      {onToggleFavorite && (
        <DropdownMenuItem onSelect={onToggleFavorite}>
          <Heart className={cn("h-4 w-4", favorited && "fill-current text-accent-sea-glass")} aria-hidden="true" />
          {favorited ? strings.itemActions.removeFavorite : strings.itemActions.addFavorite}
        </DropdownMenuItem>
      )}
      {onAddToCollection && (
        <DropdownMenuItem onSelect={onAddToCollection}>
          <FolderPlus className="h-4 w-4" aria-hidden="true" />
          {strings.collections.addToCollection}
        </DropdownMenuItem>
      )}
      {!isShow && onDownload && (
        <DropdownMenuItem onSelect={onDownload}>
          <Download className="h-4 w-4" aria-hidden="true" />
          {strings.itemActions.download}
        </DropdownMenuItem>
      )}
      {onShare && (
        <DropdownMenuItem onSelect={onShare}>
          <Share2 className="h-4 w-4" aria-hidden="true" />
          {strings.itemActions.share}
        </DropdownMenuItem>
      )}
    </>
  );
}
