import { DEFAULT_BROWSE_SEARCH } from "@/lib/browse-search";
import { useNavigate } from "@tanstack/react-router";
import { Heart } from "lucide-react";
import type { ReactNode } from "react";
import { Avatar } from "@/components/ui/Avatar";
import { Button } from "@/components/ui/Button";
import { useToggleFavorite } from "@/hooks/use-items";
import { useQueryCacheData } from "@/hooks/use-query-cache";
import { capitalizeName } from "@/lib/format";
import { itemKeys } from "@/lib/query-keys";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];
type CastSummary = components["schemas"]["CastSummary"];
type CrewSummary = components["schemas"]["CrewSummary"];

/** Collapsed list sizes — expand on demand so large casts/crews don't
 *  dominate the page. */
export const CAST_COLLAPSED = 8;
export const CREW_COLLAPSED = 6;

export function FavoriteButton({ item }: { item: ItemResponse }) {
  const toggle = useToggleFavorite(item.id);
  // The useQuery observer doesn't re-render on setQueryData (React 19 +
  // TanStack Query 5), so read the optimistically-updated value from the cache.
  const cachedItem = useQueryCacheData<ItemResponse>(itemKeys.detail(item.id));
  const favorited = cachedItem?.favorited ?? item.favorited;

  return (
    <>
      <Button
        variant="outline"
        className="gap-2"
        // Toggle from the value the user sees (the optimistic cache), never
        // the possibly-stale prop: a click during the settle→refetch window
        // must not re-send the previous direction.
        onClick={() => toggle.mutate({ favorited })}
        disabled={toggle.isPending}
        aria-pressed={favorited}
      >
        <Heart
          className={cn("h-4 w-4", favorited && "fill-current text-accent-sea-glass")}
          aria-hidden="true"
        />
        {favorited ? strings.detail.unfavorite : strings.detail.favorite}
      </Button>
      {toggle.isError && (
        <span role="alert" className="text-label-md text-error">
          {strings.detail.favoriteFailed}
        </span>
      )}
    </>
  );
}

export function PersonLink({
  person,
  children,
  className,
}: {
  person: CastSummary | CrewSummary;
  children: ReactNode;
  className?: string;
}) {
  const navigate = useNavigate();
  return (
    <button
      type="button"
      // Visible name is capitalizeName'd (see CreditRow) — the label must match.
      aria-label={strings.detail.openPerson(capitalizeName(person.name))}
      // `person_id` is the people-table id (`id` is the credit-row id).
      onClick={() => void navigate({ to: "/person/$id", params: { id: person.person_id }, search: DEFAULT_BROWSE_SEARCH })}
      className={cn("text-left transition-colors hover:text-accent-sea-glass", className)}
    >
      {children}
    </button>
  );
}

/** One cast/crew row: avatar + name + role. Shared by item, show, and season
 *  detail pages (same capitalization rule as the search People tab — only
 *  all-lowercase words get a leading capital, so acronyms like "RZA" stay). */
export function CreditRow({ person, role }: { person: CastSummary | CrewSummary; role: string | null | undefined }) {
  const name = capitalizeName(person.name);
  return (
    <li>
      <PersonLink person={person} className="group flex w-full items-center gap-4">
        <Avatar
          name={name}
          src={person.headshot_url}
          size="xl"
          className="transition-transform duration-200 group-hover:scale-105"
        />
        <div className="min-w-0">
          <p className="truncate text-body-lg font-medium text-on-surface transition-colors group-hover:text-accent-sea-glass">
            {name}
          </p>
          {role && (
            <p className="truncate text-body-md text-on-surface-variant transition-colors group-hover:text-accent-sea-glass">
              {role}
            </p>
          )}
        </div>
      </PersonLink>
    </li>
  );
}

export function ExpandToggle({
  expanded,
  count,
  limit,
  onToggle,
}: {
  expanded: boolean;
  count: number;
  limit: number;
  onToggle: () => void;
}) {
  if (count <= limit) return null;
  return (
    <Button variant="ghost" size="sm" onClick={onToggle} className="mt-2">
      {expanded ? strings.detail.showLess : strings.detail.showMore}
    </Button>
  );
}
