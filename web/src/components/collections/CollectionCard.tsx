import { Layers, Sparkles } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { strings } from "@/lib/strings";

export interface CollectionCardProps {
  name: string;
  itemCount: number;
  type: "smart" | "manual";
  /** Required: an unclickable card must not render as a button. */
  onClick: () => void;
}

/** Collection grid card — icon, name, count, type badge (08). Props only:
 *  no mock/API type coupling, so the swap touches only the call site. */
export function CollectionCard({ name, itemCount, type, onClick }: CollectionCardProps) {
  const isSmart = type === "smart";
  return (
    <button
      type="button"
      onClick={onClick}
      className="group flex flex-col gap-3 rounded-xl border border-outline-variant/30 bg-surface-container p-5 text-left transition-all duration-200 hover:-translate-y-0.5 hover:border-outline-variant hover:shadow-lg"
    >
      <span className="flex h-12 w-12 items-center justify-center rounded-lg bg-secondary-container text-on-secondary-container transition-colors group-hover:bg-accent-sea-glass/15 group-hover:text-accent-sea-glass">
        {isSmart ? <Sparkles className="h-6 w-6" aria-hidden="true" /> : <Layers className="h-6 w-6" aria-hidden="true" />}
      </span>
      <span>
        <span className="block font-medium text-on-surface">{name}</span>
        <span className="mt-1 block text-label-md text-on-surface-variant">{strings.collections.items(itemCount)}</span>
      </span>
      <Badge variant={isSmart ? "accent" : "muted"} className="w-fit">
        {isSmart ? strings.collections.smart : strings.collections.manual}
      </Badge>
    </button>
  );
}
