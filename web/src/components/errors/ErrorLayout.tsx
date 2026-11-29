import type { ReactNode } from "react";
import { Link } from "@tanstack/react-router";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { WavePattern } from "@/components/WavePattern";
import { strings } from "@/lib/strings";

/** Full-bleed error/offline backdrop shared by the 4xx/5xx pages (16). */
export function ErrorLayout({
  icon,
  title,
  body,
  children,
}: {
  icon: ReactNode;
  title: string;
  body: string;
  children?: ReactNode;
}) {
  return (
    <div className="maritime-gradient vignette relative flex min-h-screen flex-col items-center justify-center overflow-hidden p-6 text-center">
      <div className="pointer-events-none absolute inset-0 opacity-5">
        <WavePattern fill className="h-full w-full text-on-surface" />
      </div>
      <div className="relative z-10 flex max-w-md flex-col items-center gap-5">
        <div className="flex h-20 w-20 items-center justify-center rounded-full border border-outline-variant/50 bg-primary-container text-accent-sea-glass">
          {icon}
        </div>
        <div className="space-y-2">
          <h1 className="text-headline-lg font-headline-lg text-on-surface">{title}</h1>
          <p className="text-body-md text-on-surface-variant">{body}</p>
        </div>
        {children}
      </div>
    </div>
  );
}

/** Brand mark used on error pages. */
export function ErrorBrand() {
  return (
    <span className="flex items-center gap-2 text-headline-md font-headline-md text-accent-sea-glass">
      <MarinerMark size={28} aria-hidden="true" />
      {strings.brand.name}
    </span>
  );
}

/** Quiet "back home" link used across error pages. */
export function BackHomeLink() {
  return (
    <Link to="/login" className="rounded-lg bg-accent-sea-glass px-5 py-2.5 text-label-md uppercase tracking-wider text-on-primary transition-colors hover:bg-accent-sea-glass/90">
      {strings.errorPages.backHome}
    </Link>
  );
}
