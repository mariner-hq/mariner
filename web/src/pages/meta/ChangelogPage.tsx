import { Link } from "@tanstack/react-router";
import { ChangelogList, ChangelogSkeleton } from "@/components/ChangelogList";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { useChangelog } from "@/hooks/use-meta";
import { strings } from "@/lib/strings";

export function ChangelogPage() {
  return (
    <main className="mx-auto max-w-3xl px-gutter-mobile py-10">
      <Link to="/about" className="text-sm text-accent-sea-glass hover:underline">
        {strings.about.title}
      </Link>
      <header className="my-8">
        <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{strings.changelog.title}</h1>
        <p className="mt-2 text-body-md text-on-surface-variant">{strings.changelog.body}</p>
      </header>
      <ChangelogFeed />
    </main>
  );
}

export function ChangelogFeed() {
  const { data, isLoading, isError, refetch } = useChangelog();
  if (isLoading) return <ChangelogSkeleton />;
  if (isError) {
    return (
      <ErrorState
        role="status"
        title={strings.changelog.loadError}
        action={
          <Button variant="outline" size="sm" onClick={() => void refetch()}>
            {strings.changelog.retry}
          </Button>
        }
      />
    );
  }
  return <ChangelogList entries={data ?? []} />;
}
