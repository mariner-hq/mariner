import { useNavigate, useSearch } from "@tanstack/react-router";
import { PersonCard } from "@/components/media/PersonCard";
import { Avatar } from "@/components/ui/Avatar";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Button } from "@/components/ui/Button";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { BrowseToolbar } from "@/components/browse/BrowseToolbar";
import { usePeopleList } from "@/hooks/use-people";
import { capitalizeName } from "@/lib/format";
import type { ViewMode } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import { gridIsLoading } from "@/lib/browse-search";
import { DEFAULT_BROWSE_SEARCH } from "@/lib/browse-search";

/** The role chips the people list can filter by. */
const ROLE_OPTIONS = [
  { value: "actor", label: strings.peopleList.roleActor },
  { value: "director", label: strings.peopleList.roleDirector },
  { value: "writer", label: strings.peopleList.roleWriter },
] as const;

/** All people (cast + crew) in the library, ordered and viewed per the URL —
 *  browsing by person (the "People" nav destination). */
export function PeopleListPage() {
  const navigate = useNavigate();
  const search = useSearch({ from: "/auth-guard/shell/people" });
  const { sort, roles, view } = search;
  const roleList = roles.length > 0 ? roles.split(",") : [];
  const {
    items: people = [],
    total,
    hasMore,
    loadMore,
    isLoading,
    isFetching,
    isError,
    refetch,
  } = usePeopleList(sort, roleList);

  function navigatePeople(next: { sort?: string; roles?: string; view?: ViewMode }) {
    void navigate({ to: "/people", search: { sort, roles, view, ...next } });
  }

  function toggleRole(role: string) {
    const next = roleList.includes(role)
      ? roleList.filter((entry) => entry !== role)
      : [...roleList, role];
    navigatePeople({ roles: next.join(",") });
  }

  function openPerson(id: string) {
    void navigate({ to: "/person/$id", params: { id }, search: DEFAULT_BROWSE_SEARCH });
  }

  console.log("PEOPLE-STATE", { len: people.length, total, isLoading, isFetching, isError, view });
  const contentLoading = gridIsLoading(people.length, { isLoading, isFetching, total });

  return (
    <div className="pb-8 px-4 pt-6 md:px-6">
      <BrowseToolbar
        heading={
          <div>
            <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">
              {strings.peopleList.title}
            </h1>
            <p className="mt-2 text-numeral-data text-on-surface-variant">
              {strings.peopleList.count(total)}
            </p>
          </div>
        }
        sort={sort}
        view={view}
        onSortChange={(next) => navigatePeople({ sort: next })}
        onViewChange={(next) => navigatePeople({ view: next })}
        actions={
          <div role="group" aria-label={strings.peopleList.roleFilter} className="flex flex-wrap gap-1.5">
            {ROLE_OPTIONS.map((role) => (
              <button
                key={role.value}
                type="button"
                aria-pressed={roleList.includes(role.value)}
                onClick={() => toggleRole(role.value)}
                className={cn(
                  "inline-flex h-9 items-center rounded-full border px-3 text-label-md transition-colors",
                  roleList.includes(role.value)
                    ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                    : "border-outline-variant text-on-surface-variant hover:text-on-surface",
                )}
              >
                {role.label}
              </button>
            ))}
          </div>
        }
      />

      {isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : contentLoading ? (
        <PosterGridSkeleton count={12} className="mt-0" />
      ) : people.length === 0 ? (
        <EmptyState
          title={
            roleList.length > 0 ? strings.peopleList.noMatchesTitle : strings.peopleList.emptyTitle
          }
          body={
            roleList.length > 0 ? strings.peopleList.noMatchesBody : strings.peopleList.emptyBody
          }
        />
      ) : view === "list" ? (
        <ul className="divide-y divide-outline-variant/20">
          {people.map((person) => (
            <li key={person.id}>
              <button
                type="button"
                onClick={() => openPerson(person.id)}
                className="flex w-full items-center gap-4 rounded-lg px-2 py-3 text-left transition-colors hover:bg-surface-container"
              >
                <Avatar name={person.name} src={person.headshot_url} size="md" />
                <div className="min-w-0 flex-1">
                  <p className="truncate font-medium text-on-surface">{capitalizeName(person.name)}</p>
                  <p className="mt-0.5 text-label-md text-on-surface-variant">
                    {strings.peopleList.credits(person.credit_count)}
                  </p>
                </div>
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5">
          {people.map((person) => (
            <PersonCard key={person.id} person={person} onClick={() => openPerson(person.id)} />
          ))}
        </div>
      )}
      {hasMore && !contentLoading && (
        <div className="mt-8 flex justify-center">
          <LoadMoreButton loading={isFetching} onLoadMore={loadMore} />
        </div>
      )}
    </div>
  );
}
