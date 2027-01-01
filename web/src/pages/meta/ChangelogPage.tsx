import { Link } from "@tanstack/react-router";
import { ChangelogList } from "@/components/ChangelogList";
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
      <ChangelogList />
    </main>
  );
}
