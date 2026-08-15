import { useNavigate, useParams } from "@tanstack/react-router";
import { Avatar } from "@/components/ui/Avatar";
import { EmptyState } from "@/components/ui/EmptyState";
import { Skeleton } from "@/components/ui/Skeleton";
import { PosterCard } from "@/components/media/PosterCard";
import { usePerson, usePersonCredits } from "@/hooks/use-people";
import { titleCase } from "@/lib/format";
import { strings } from "@/lib/strings";

export function PersonPage() {
  const { id } = useParams({ from: "/auth-guard/shell/person/$id" });
  const navigate = useNavigate();
  const { data: person, isLoading } = usePerson(id);
  const { data: creditsPage } = usePersonCredits(id);

  if (isLoading) {
    return (
      <div className="pb-8">
        <div className="flex items-center gap-6 px-4 pt-6 md:px-6">
          <Skeleton className="h-24 w-24 rounded-full" />
          <div className="space-y-3">
            <Skeleton className="h-9 w-48" />
            <Skeleton className="h-5 w-32" />
          </div>
        </div>
        <div className="mt-10 grid grid-cols-2 gap-x-4 gap-y-8 px-4 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5 md:px-6">
          {Array.from({ length: 10 }, (_, i) => (
            <Skeleton key={i} className="aspect-2/3 w-full" />
          ))}
        </div>
      </div>
    );
  }

  if (!person) {
    return <EmptyState title={strings.person.notFound} body={strings.person.notFoundBody} />;
  }

  const credits = creditsPage?.items ?? [];

  return (
    <div className="pb-8">
      <header className="flex items-center gap-6 px-4 pt-6 md:px-6">
        <Avatar name={person.name} src={person.headshot_url} size="xl" />
        <div className="min-w-0">
          <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{titleCase(person.name)}</h1>
          <p className="mt-2 text-numeral-data text-on-surface-variant">{strings.person.credits(person.credit_count)}</p>
        </div>
      </header>

      {credits.length === 0 ? (
        <p className="mt-10 px-4 text-body-md text-on-surface-variant md:px-6">{strings.library.emptyBody}</p>
      ) : (
        <div className="mt-10 grid grid-cols-2 gap-x-4 gap-y-8 px-4 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5 md:px-6">
          {credits.map((item) => {
            const role =
              item.cast.find((entry) => entry.person_id === id)?.character_name ??
              item.crew.find((entry) => entry.person_id === id)?.job ??
              null;
            return (
              <PosterCard
                key={item.id}
                item={item}
                meta={role ?? undefined}
                onClick={() => void navigate({ to: "/item/$id", params: { id: item.id } })}
              />
            );
          })}
        </div>
      )}
    </div>
  );
}
