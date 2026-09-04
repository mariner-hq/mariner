import { PosterCard, type PosterCardData } from "@/components/media/PosterCard";

/** Renders nothing when empty, so callers can mount it unconditionally. */
export function RelatedItems({
  title,
  items,
  onSelect,
}: {
  title: string;
  items: PosterCardData[];
  onSelect: (id: string) => void;
}) {
  if (items.length === 0) return null;
  return (
    <section className="mt-12">
      <h2 className="text-headline-md font-headline-md text-on-surface">{title}</h2>
      <div className="scrollbar-hidden -mx-1 flex snap-x gap-4 overflow-x-auto px-1 pb-2">
        {items.map((item) => (
          <div key={item.id} className="w-36 shrink-0 snap-start sm:w-40">
            {/* Same overflow-strip eager-art rationale as MediaRow. */}
            <PosterCard item={item} onClick={() => onSelect(item.id)} eager />
          </div>
        ))}
      </div>
    </section>
  );
}
