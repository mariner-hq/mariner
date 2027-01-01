import { Badge } from "@/components/ui/Badge";
import { Skeleton } from "@/components/ui/Skeleton";
import type { Release } from "@/lib/changelog";
import { activeLocale, localizedLabel, strings } from "@/lib/strings";

const dates = new Intl.DateTimeFormat(activeLocale, { dateStyle: "long", timeZone: "UTC" });

/** Placeholder releases while the feed loads — same card rhythm as the list. */
export function ChangelogSkeleton() {
  return (
    <div className="space-y-4" aria-hidden="true">
      {["latest", "previous"].map(release => (
        <div key={release} className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
          <div className="flex items-center gap-3">
            <Skeleton className="h-5 w-20 rounded-full" />
            <Skeleton className="h-6 w-40" />
          </div>
          <div className="mt-4 space-y-2">
            {["heading", "summary", "details"].map(line => (
              <Skeleton key={line} className="h-4 w-3/4" />
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}

export function ChangelogList({ entries }: { entries: readonly Release[] }) {
  if (entries.length === 0) {
    return <p className="text-body-md text-on-surface-variant">{strings.changelog.empty}</p>;
  }

  return (
    <div className="space-y-4">
      {entries.map((release, index) => (
        <details key={release.version} open={index === 0} className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
          <summary className="cursor-pointer space-x-3 text-on-surface">
            <bdi>{strings.changelog.version(release.version)}</bdi>
            {index === 0 && <Badge variant="accent">{strings.changelog.latest}</Badge>}
            {release.date && (
              <time dateTime={release.date} className="text-label-md text-on-surface-variant">
                {strings.changelog.released(dates.format(new Date(release.date)))}
              </time>
            )}
          </summary>
          {release.sections.map(({ heading, paragraphs, bullets }) => (
            <section key={heading} className="mt-5 space-y-2 text-body-md text-on-surface-variant wrap-anywhere">
              {heading && <h2 className="font-semibold text-on-surface">{localizedLabel(strings.changelog.categories, heading)}</h2>}
              {paragraphs.map((text) => <p lang="en" dir="ltr" key={text}>{text}</p>)}
              {bullets.length > 0 && (
                <ul lang="en" dir="ltr" className="list-disc space-y-2 ps-5">
                  {bullets.map((text) => <li key={text}>{text}</li>)}
                </ul>
              )}
            </section>
          ))}
        </details>
      ))}
    </div>
  );
}
