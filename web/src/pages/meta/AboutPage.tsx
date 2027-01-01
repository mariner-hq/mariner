import type { ReactNode } from "react";
import { Link } from "@tanstack/react-router";
import { ArrowLeft, ExternalLink as ExternalLinkIcon } from "lucide-react";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { SupportLinks } from "@/components/SupportLinks";
import { WavePattern } from "@/components/WavePattern";
import { strings } from "@/lib/strings";

/** Outbound source link. Opens in a new tab so the credits page stays put. */
function SourceLink({ href, label }: { href: string; label: string }) {
  return (
    <a
      href={href}
      target="_blank"
      rel="noreferrer noopener"
      className="inline-flex items-center gap-1 text-accent-sea-glass transition-colors hover:text-on-surface"
    >
      {label}
      <ExternalLinkIcon className="h-3.5 w-3.5" aria-hidden="true" />
    </a>
  );
}

function LicenseLink({ href }: { href: string }) {
  return (
    <a
      href={href}
      target="_blank"
      rel="noreferrer noopener"
      className="text-accent-sea-glass transition-colors hover:text-on-surface"
    >
      {strings.about.licenseLabel}
    </a>
  );
}

function ProviderCard({
  name,
  logo,
  logoAlt,
  href,
  linkLabel,
  children,
}: {
  name: string;
  logo?: string;
  logoAlt?: string;
  href: string;
  linkLabel: string;
  children: ReactNode;
}) {
  return (
    <article className="flex h-full flex-col rounded-xl border border-outline-variant/30 bg-surface-container-high p-5">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <h3 className="text-headline-md font-headline-md text-on-surface">{name}</h3>
        <SourceLink href={href} label={linkLabel} />
      </div>
      {logo && (
        <div className="mt-4 flex h-10 items-center">
          <a
            href={href}
            target="_blank"
            rel="noreferrer noopener"
            className="flex min-w-0 max-w-full items-center"
          >
            <img
              src={logo}
              alt={logoAlt ?? name}
              className="max-h-10 w-auto max-w-full object-contain"
            />
          </a>
        </div>
      )}
      <div className="mt-3 space-y-1 text-body-sm text-on-surface-variant">{children}</div>
    </article>
  );
}

/** Public attribution page required by the metadata providers: the TMDb
 *  notice and approved logo, TheTVDB's direct link, and the TVmaze credit. */
export function AboutPage() {
  return (
    <div className="welcome-canvas relative min-h-screen overflow-hidden">
      <div className="pointer-events-none absolute inset-0 opacity-5">
        <WavePattern fill className="h-full w-full text-on-surface" />
      </div>
      <div className="relative z-10 mx-auto w-full max-w-5xl px-gutter-mobile py-10 md:px-gutter-desktop">
        <Link
          to="/"
          className="inline-flex items-center gap-2 text-sm text-on-surface-variant transition-colors hover:text-on-surface"
        >
          <ArrowLeft className="h-4 w-4" aria-hidden="true" />
          {strings.common.back}
        </Link>

        <header className="mt-8">
          <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">
            {strings.about.title}
          </h1>
          <p className="mt-2 text-body-md text-on-surface-variant">{strings.about.body}</p>
        </header>

        <main className="mt-8 space-y-6">
          <section className="rounded-2xl border chrome-border bg-surface/75 p-8 shadow-xl backdrop-blur-xl">
            <div className="flex flex-col items-center gap-5 text-center sm:flex-row sm:text-left">
              <MarinerMark size={112} className="shrink-0" aria-hidden="true" />
              <div>
                <h2 className="text-display-hero font-display-hero tracking-tight text-on-surface">
                  {strings.brand.wordmark}
                </h2>
                <p className="text-label-md uppercase tracking-widest text-on-surface-variant">
                  {strings.brand.wordmarkTagline}
                </p>
                <p className="mt-3 text-body-md text-on-surface-variant">
                  {strings.about.mariner.license}
                </p>
                <Link to="/changelog" className="mt-3 inline-block text-accent-sea-glass hover:underline">
                  {strings.changelog.title}
                </Link>
              </div>
            </div>
          </section>

          <section className="rounded-xl border border-outline-variant/30 bg-surface-container-high p-6">
            <h2 className="text-headline-sm font-headline-sm">
              <Link to="/donate" className="text-accent-sea-glass hover:underline">{strings.support.title}</Link>
            </h2>
            <p className="mt-2 text-body-md text-on-surface-variant">{strings.support.body}</p>
            <SupportLinks />
          </section>

          <section className="rounded-xl border border-outline-variant/30 bg-surface-container-high p-6">
            <h2 className="text-headline-sm font-headline-sm text-on-surface">
              {strings.about.sourcesHeading}
            </h2>

            <article className="mt-5 rounded-xl border border-outline-variant/30 bg-surface-container-low p-5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <h3 className="text-headline-md font-headline-md text-on-surface">
                  {strings.about.tmdb.heading}
                </h3>
                <SourceLink
                  href={strings.about.tmdb.link}
                  label={strings.about.tmdb.linkLabel}
                />
              </div>
              <a
                href={strings.about.tmdb.link}
                target="_blank"
                rel="noreferrer noopener"
                className="mt-4 block w-full max-w-96"
              >
                <img
                  src="/providers/tmdb.svg"
                  alt={strings.about.tmdb.logoAlt}
                  width={489}
                  height={35}
                  className="block h-auto w-full"
                />
              </a>
              <p className="mt-4 rounded-lg border border-outline-variant/30 bg-surface-container p-4 text-body-md text-on-surface">
                {strings.about.tmdb.notice}
              </p>
            </article>

            <div className="mt-4 grid gap-4 sm:grid-cols-2">
              <ProviderCard
                name={strings.about.tvdb.heading}
                logo="/providers/tvdb.png"
                logoAlt={strings.about.tvdb.logoAlt}
                href={strings.about.tvdb.link}
                linkLabel={strings.about.tvdb.linkLabel}
              >
                <p>{strings.about.tvdb.notice}</p>
              </ProviderCard>

              <ProviderCard
                name={strings.about.tvmaze.heading}
                logo="/providers/tvmaze.png"
                logoAlt={strings.about.tvmaze.logoAlt}
                href={strings.about.tvmaze.link}
                linkLabel={strings.about.tvmaze.linkLabel}
              >
                <p>{strings.about.tvmaze.notice}</p>
                <p className="text-xs">
                  <LicenseLink href={strings.about.tvmaze.licenseUrl} />
                </p>
              </ProviderCard>

              <ProviderCard
                name={strings.about.opensubtitles.heading}
                href={strings.about.opensubtitles.link}
                linkLabel={strings.about.opensubtitles.linkLabel}
              >
                <p>
                  {strings.about.opensubtitles.creditPrefix}{" "}
                  <a
                    href={strings.about.opensubtitles.link}
                    target="_blank"
                    rel="noreferrer noopener"
                    className="text-accent-sea-glass transition-colors hover:text-on-surface"
                  >
                    {strings.about.opensubtitles.linkLabel}
                  </a>
                </p>
              </ProviderCard>

              <ProviderCard
                name={strings.about.subdl.heading}
                logo="/providers/subdl.png"
                logoAlt={strings.about.subdl.logoAlt}
                href={strings.about.subdl.link}
                linkLabel={strings.about.subdl.linkLabel}
              >
                <p>{strings.about.subdl.notice}</p>
              </ProviderCard>

              <ProviderCard
                name={strings.about.musicbrainz.heading}
                logo="/providers/musicbrainz.svg"
                logoAlt={strings.about.musicbrainz.logoAlt}
                href={strings.about.musicbrainz.link}
                linkLabel={strings.about.musicbrainz.linkLabel}
              >
                <p>{strings.about.musicbrainz.notice}</p>
                <p className="text-xs">
                  {strings.about.musicbrainz.logoNote}{" "}
                  <LicenseLink href={strings.about.musicbrainz.licenseUrl} />
                </p>
              </ProviderCard>

              <ProviderCard
                name={strings.about.wikipedia.heading}
                logo="/providers/wikipedia.png"
                logoAlt={strings.about.wikipedia.logoAlt}
                href={strings.about.wikipedia.link}
                linkLabel={strings.about.wikipedia.linkLabel}
              >
                <p>{strings.about.wikipedia.notice}</p>
                <p className="text-xs">{strings.about.wikipedia.trademark}</p>
              </ProviderCard>

              <ProviderCard
                name={strings.about.itunes.heading}
                href={strings.about.itunes.link}
                linkLabel={strings.about.itunes.linkLabel}
              >
                <p>{strings.about.itunes.notice}</p>
                <p className="text-xs">{strings.about.itunes.trademark}</p>
              </ProviderCard>
            </div>
          </section>
        </main>
      </div>
    </div>
  );
}
