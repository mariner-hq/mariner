import { useNavigate, useParams } from "@tanstack/react-router";
import { Avatar } from "@/components/ui/Avatar";
import { EmptyState } from "@/components/ui/EmptyState";
import { Skeleton } from "@/components/ui/Skeleton";
import { PosterCard } from "@/components/media/PosterCard";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { usePerson, usePersonCredits } from "@/hooks/use-people";
import { entryId, entryPosterCard, isTvEntry } from "@/lib/library-item";
import { capitalizeName } from "@/lib/format";
import { strings } from "@/lib/strings";

export function PersonPage() {
  const { id } = useParams({ from: "/auth-guard/shell/person/$id" });
  const navigate = useNavigate();
  const { data: person, isLoading } = usePerson(id);
  const { data: creditsPage, isLoading: creditsLoading } = usePersonCredits(id);

  const credits = creditsPage?.items ?? [];
  // The ambient backdrop echoes the first credited item with art.
  usePosterDefault(credits.map(entryPosterCard).find((item) => item.poster_url)?.poster_url ?? null);

  // The credits fetch resolves separately from the person — the page must
  // keep its skeleton until BOTH are here, never flash "no credits" mid-load.
  if (isLoading || creditsLoading) {
    return (
      <div className="pb-8">
        <div className="flex items-center gap-6 px-4 pt-6 md:px-6">
          <Skeleton className="h-24 w-24 rounded-full" />
          <div className="space-y-3">
            <Skeleton className="h-9 w-48" />
            <Skeleton className="h-5 w-32" />
          </div>
        </div>
        <PosterGridSkeleton count={10} className="mt-10 px-4 md:px-6" />
      </div>
    );
  }

  if (!person) {
    return <EmptyState title={strings.person.notFound} body={strings.person.notFoundBody} />;
  }

  const name = capitalizeName(person.name);

  return (
    <div className="pb-8">
      <header className="flex items-center gap-6 px-4 pt-6 md:px-6">
        <Avatar name={name} src={person.headshot_url} size="xl" />
        <div className="min-w-0">
          <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{name}</h1>
          <p className="mt-2 text-numeral-data text-on-surface-variant">{strings.person.credits(person.credit_count)}</p>
        </div>
      </header>

      {credits.length === 0 ? (
        <EmptyState className="mt-6" title={strings.person.noCreditsTitle} body={strings.person.noCreditsBody} />
      ) : (
        <div className="mt-10 grid grid-cols-2 gap-x-4 gap-y-8 px-4 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5 md:px-6">
          {credits.map((entry) => {
            // Shows surface whole (episodes roll up) and carry no per-role
            // cast/crew — only media items get the character/job meta line.
            const role = isTvEntry(entry)
              ? null
              : (entry.item.cast.find((item) => item.person_id === id)?.character_name ??
                entry.item.crew.find((item) => item.person_id === id)?.job ??
                null);
            return (
              <PosterCard
                key={entryId(entry)}
                item={entryPosterCard(entry)}
                meta={role ?? undefined}
                onClick={() => {
                  if (isTvEntry(entry)) {
                    void navigate({ to: "/show/$id", params: { id: entry.show.id } });
                  } else {
                    void navigate({ to: "/item/$id", params: { id: entry.item.id } });
                  }
                }}
              />
            );
          })}
        </div>
      )}
    </div>
  );
}
