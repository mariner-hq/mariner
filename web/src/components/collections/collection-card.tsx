import { Layers, Sparkles } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import type { MockCollection } from "@/hooks/use-collections";
import { strings } from "@/lib/strings";

/** Collection grid card — icon, name, count, type badge (08). */
export function CollectionCard({ collection, onClick }: { collection: MockCollection; onClick?: () => void }) {
  const isSmart = collection.type === "smart";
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
        <span className="block font-medium text-on-surface">{collection.name}</span>
        <span className="mt-1 block text-label-md text-on-surface-variant">
          {strings.collections.items(collection.items.length)}
        </span>
      </span>
      <Badge variant={isSmart ? "accent" : "muted"} className="w-fit">
        {isSmart ? strings.collections.smart : strings.collections.manual}
      </Badge>
    </button>
  );
}
