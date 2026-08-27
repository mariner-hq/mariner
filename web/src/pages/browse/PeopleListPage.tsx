import { useNavigate } from "@tanstack/react-router";
import { PersonCard } from "@/components/media/PersonCard";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Button } from "@/components/ui/Button";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { usePeopleList } from "@/hooks/use-people";
import { strings } from "@/lib/strings";

/** All people (cast + crew) in the library, ordered by credit count
 *  (descending) with paginated loading — browsing by person (the "People"
 *  nav destination). */
export function PeopleListPage() {
  const navigate = useNavigate();
  const {
    items: people = [],
    total,
    hasMore,
    loadMore,
    isLoading,
    isFetching,
    isError,
    refetch,
  } = usePeopleList();

  if (isLoading) {
    return (
      <div className="pb-8">
        <header className="px-4 pt-6 md:px-6">
          <div className="h-10 w-40 animate-pulse rounded bg-surface-container-high" />
          <div className="mt-2 h-5 w-24 animate-pulse rounded bg-surface-container-high" />
        </header>
        <PosterGridSkeleton count={12} className="mt-10 px-4 md:px-6" />
      </div>
    );
  }

  if (isError) {
    return (
      <ErrorState
        title={strings.error.generic}
        action={
          <Button variant="outline" onClick={() => void refetch()}>
            {strings.error.retry}
          </Button>
        }
      />
    );
  }

  if (people.length === 0) {
    return <EmptyState title={strings.peopleList.emptyTitle} body={strings.peopleList.emptyBody} />;
  }

  return (
    <div className="pb-8">
      <header className="px-4 pt-6 md:px-6">
        <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{strings.peopleList.title}</h1>
        <p className="mt-2 text-numeral-data text-on-surface-variant">{strings.peopleList.count(total)}</p>
      </header>
      <div className="mt-8 grid grid-cols-2 gap-x-4 gap-y-8 px-4 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5 md:px-6">
        {people.map((person) => (
          <PersonCard
            key={person.id}
            person={person}
            onClick={() => void navigate({ to: "/person/$id", params: { id: person.id } })}
          />
        ))}
      </div>
      {hasMore && (
        <div className="mt-8 flex justify-center">
          <LoadMoreButton loading={isFetching} onLoadMore={loadMore} />
        </div>
      )}
    </div>
  );
}
