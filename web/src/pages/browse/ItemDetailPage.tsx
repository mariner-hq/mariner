import { useState } from "react";
import { useNavigate, useParams } from "@tanstack/react-router";
import { Clapperboard, Heart, MoreHorizontal, Play, RotateCcw } from "lucide-react";
import { Avatar } from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { EmptyState } from "@/components/ui/empty-state";
import { mockBackdrop } from "@/lib/art";
import { useItem, useProgressMap } from "@/hooks/use-items";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export function ItemDetailPage() {
  const { id } = useParams({ from: "/auth-guard/shell/item/$id" });
  const navigate = useNavigate();
  const { data: item } = useItem(id);
  const { data: progressMap } = useProgressMap();
  const [favorited, setFavorited] = useState(item?.favorited ?? false);

  if (!item) {
    return (
      <EmptyState title={strings.detail.notFound} body={strings.detail.notFoundBody} />
    );
  }

  const progress = progressMap[item.id];
  const metaLine = [
    strings.detail.yearAndRating(item.year, item.content_rating),
    item.runtime ? strings.detail.runtime(item.runtime) : null,
  ]
    .filter(Boolean)
    .join(" · ");

  return (
    <div className="pb-8">
      {/* Hero backdrop */}
      <div className="relative -mx-gutter-mobile h-72 overflow-hidden md:-mx-gutter-desktop md:h-96">
        <img src={mockBackdrop(item.id)} alt="" className="h-full w-full object-cover" />
        <div className="absolute inset-0 bg-gradient-to-t from-background via-background/40 to-transparent" />
      </div>

      {/* Poster + identity */}
      <div className="relative z-10 -mt-24 flex flex-col gap-6 md:-mt-28 md:flex-row md:items-end">
        <img
          src={item.poster_url ?? undefined}
          alt={item.title ?? item.id}
          className="h-56 w-40 shrink-0 self-start rounded-xl border border-outline-variant/40 bg-surface-container object-cover shadow-2xl md:h-64 md:w-44"
        />
        <div className="min-w-0 flex-1">
          <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">
            {item.title}
          </h1>
          <p className="mt-2 text-numeral-data text-on-surface-variant">{metaLine}</p>
          {item.genres.length > 0 && (
            <div className="mt-3 flex flex-wrap gap-2">
              {item.genres.map((genre) => (
                <Badge key={genre.id} variant="muted">
                  {genre.name}
                </Badge>
              ))}
            </div>
          )}
          <div className="mt-5 flex flex-wrap items-center gap-3">
            <Button variant="accent" className="gap-2" onClick={() => void navigate({ to: "/player/$id", params: { id } })}>
              <Play className="h-4 w-4 fill-current" aria-hidden="true" />
              {typeof progress === "number" && progress > 0 ? strings.detail.resume : strings.detail.play}
            </Button>
            <Button
              variant="outline"
              className="gap-2"
              onClick={() => setFavorited((value) => !value)}
              aria-pressed={favorited}
            >
              <Heart className={cn("h-4 w-4", favorited && "fill-current text-accent-sea-glass")} aria-hidden="true" />
              {favorited ? strings.detail.unfavorite : strings.detail.favorite}
            </Button>
            <DropdownMenu
              label={strings.itemActions.moreActions(item.title ?? item.id)}
              trigger={
                <span className="flex h-9 w-9 items-center justify-center rounded-md border border-outline-variant text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface">
                  <MoreHorizontal className="h-4 w-4" />
                </span>
              }
            >
              <DropdownMenuItem onSelect={() => {}}>
                <Clapperboard className="h-4 w-4" aria-hidden="true" />
                {strings.detail.cast}
              </DropdownMenuItem>
              {typeof progress === "number" && (
                <DropdownMenuItem onSelect={() => {}}>
                  <RotateCcw className="h-4 w-4" aria-hidden="true" />
                  {strings.detail.resume}
                </DropdownMenuItem>
              )}
            </DropdownMenu>
          </div>
        </div>
      </div>

      {/* Details */}
      <div className="mt-10 grid gap-10 md:grid-cols-3">
        <div className="space-y-8 md:col-span-2">
          {item.overview && (
            <section>
              <h2 className="text-headline-md font-headline-md text-on-surface">{strings.detail.overview}</h2>
              <p className="mt-3 max-w-prose text-body-lg leading-relaxed text-on-surface-variant">
                {item.overview}
              </p>
            </section>
          )}
          {item.cast.length > 0 && (
            <section>
              <h2 className="text-headline-md font-headline-md text-on-surface">{strings.detail.cast}</h2>
              <ul className="mt-4 grid grid-cols-2 gap-4 sm:grid-cols-3">
                {item.cast.map((person) => (
                  <li key={person.id} className="flex items-center gap-3">
                    <Avatar name={person.name} src={person.headshot_url} size="lg" />
                    <div className="min-w-0">
                      <p className="truncate text-body-md font-medium text-on-surface">{person.name}</p>
                      {person.character_name && (
                        <p className="truncate text-label-md text-on-surface-variant">{person.character_name}</p>
                      )}
                    </div>
                  </li>
                ))}
              </ul>
            </section>
          )}
          {item.crew.length > 0 && (
            <section>
              <h2 className="text-headline-md font-headline-md text-on-surface">{strings.detail.crew}</h2>
              <ul className="mt-3 space-y-1.5">
                {item.crew.map((person) => (
                  <li key={person.id} className="text-body-md text-on-surface-variant">
                    <span className="text-on-surface">{person.name}</span> — {person.job}
                  </li>
                ))}
              </ul>
            </section>
          )}
        </div>

        <aside className="space-y-4">
          {[
            { label: strings.detail.yearAndRating(item.year ?? 0), value: item.year ? String(item.year) : null },
            { label: strings.detail.runtime(item.runtime ?? 0), value: item.runtime ? strings.detail.runtime(item.runtime) : null },
          ]
            .filter((entry) => entry.value)
            .map((entry) => (
              <div key={entry.label} className="flex items-center justify-between border-b border-outline-variant/20 pb-3">
                <span className="text-label-md uppercase tracking-wider text-on-surface-variant">{entry.label}</span>
                <span className="text-body-md text-on-surface">{entry.value}</span>
              </div>
            ))}
        </aside>
      </div>
    </div>
  );
}
