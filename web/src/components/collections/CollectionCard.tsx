import { Layers, Sparkles } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { strings } from "@/lib/strings";

export interface CollectionCardProps {
  name: string;
  /** Manual collections carry a server-side item count; smart playlists
   *  don't (their set is evaluated at read time). */
  itemCount?: number;
  kind: "collection" | "smart";
  /** Required: an unclickable card must not render as a button. */
  onClick: () => void;
}

/** Collection grid card; presentational only, so it has no API coupling. */
export function CollectionCard({ name, itemCount, kind, onClick }: CollectionCardProps) {
  const isSmart = kind === "smart";
  return (
    <button
      type="button"
      onClick={onClick}
      className="collection-sleeve group flex min-h-52 flex-col justify-between gap-5 rounded-2xl border chrome-border bg-surface-container p-6 text-start transition duration-150 motion-allowed:hover:-translate-y-1 hover:border-outline-variant hover:bg-surface-container-high"
    >
      <span className="flex h-12 w-12 items-center justify-center rounded-lg bg-secondary-container text-on-secondary-container transition-colors group-hover:bg-accent-sea-glass/15 group-hover:text-accent-sea-glass">
        {isSmart ? <Sparkles className="h-6 w-6" aria-hidden="true" /> : <Layers className="h-6 w-6" aria-hidden="true" />}
      </span>
      <span>
        <span className="block wrap-break-word text-headline-md font-semibold tracking-tight text-on-surface">{name}</span>
        {itemCount !== undefined && (
          <span className="mt-1 block text-label-md text-on-surface-variant">{strings.collections.items(itemCount)}</span>
        )}
      </span>
      {isSmart && (
        <Badge variant="accent" className="w-fit">
          {strings.collections.smart}
        </Badge>
      )}
    </button>
  );
}
