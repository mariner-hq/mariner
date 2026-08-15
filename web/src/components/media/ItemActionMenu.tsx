import { Download, FolderPlus, Heart, Play, Share2 } from "lucide-react";
import { DropdownMenuItem } from "@/components/ui/DropdownMenu";
import type { components } from "@/types/api";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

type SearchResultItem = components["schemas"]["SearchResultItem"];

export interface ItemActionMenuProps {
  /** A media item (movie/music) or a whole TV show — episodes never carry a
   *  menu (they surface as their show on every grid). */
  item: SearchResultItem;
  onPlay?: () => void;
  onToggleFavorite?: () => void;
  onAddToCollection?: () => void;
  onDownload?: () => void;
  onShare?: () => void;
}

export function ItemActionMenu({ item, onPlay, onToggleFavorite, onAddToCollection, onDownload, onShare }: ItemActionMenuProps) {
  const favorited = "favorited" in item && item.favorited;
  return (
    <>
      {onPlay && (
        <DropdownMenuItem onSelect={onPlay}>
          <Play className="h-4 w-4" aria-hidden="true" />
          {strings.itemActions.play}
        </DropdownMenuItem>
      )}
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
      {onDownload && (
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
