import { Download, Heart, Play, PlusCircle, Share2 } from "lucide-react";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import type { components } from "@/types/api";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

type ItemResponse = components["schemas"]["ItemResponse"];

export interface ItemActionMenuProps {
  item: ItemResponse;
  onPlay?: () => void;
  onToggleFavorite?: () => void;
  onAddToPlaylist?: () => void;
  onDownload?: () => void;
  onShare?: () => void;
}

/** Standard per-item overflow menu (08 item action menu overlay). */
export function ItemActionMenu({ item, onPlay, onToggleFavorite, onAddToPlaylist, onDownload, onShare }: ItemActionMenuProps) {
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
          <Heart className={cn("h-4 w-4", item.favorited && "fill-current text-accent-sea-glass")} aria-hidden="true" />
          {item.favorited ? strings.itemActions.removeFavorite : strings.itemActions.addFavorite}
        </DropdownMenuItem>
      )}
      {onAddToPlaylist && (
        <DropdownMenuItem onSelect={onAddToPlaylist}>
          <PlusCircle className="h-4 w-4" aria-hidden="true" />
          {strings.itemActions.addToPlaylist}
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
