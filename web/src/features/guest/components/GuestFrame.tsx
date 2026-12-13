import type { ReactNode } from "react";
import { useNavigate } from "@tanstack/react-router";
import { ArrowLeft } from "lucide-react";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { strings } from "@/lib/strings";

/** Guest-page chrome; the back action always returns to the token's scope root. */
export function GuestFrame({
  token,
  title,
  subtitle,
  children,
}: {
  token: string;
  title?: string;
  subtitle?: string;
  children: ReactNode;
}) {
  const navigate = useNavigate();
  return (
    <div className="min-h-screen bg-background">
      <header className="flex h-16 items-center justify-between border-b border-outline-variant bg-surface px-gutter-desktop">
        <button
          type="button"
          aria-label={strings.common.back}
          onClick={() => void navigate({ to: "/share/$token", params: { token } })}
          className="rounded-full p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
        >
          <ArrowLeft className="h-5 w-5" />
        </button>
        <span className="flex items-center gap-2 text-headline-md font-headline-md text-accent-sea-glass">
          <MarinerMark size={28} aria-hidden="true" />
          {strings.brand.name}
        </span>
        <span className="w-9" aria-hidden="true" />
      </header>
      <main className="content-main px-gutter-mobile py-8 md:px-gutter-desktop">
        {title && (
          <h1 className="text-headline-lg font-headline-lg text-on-surface">{title}</h1>
        )}
        {subtitle && <p className="mt-1 text-body-md text-on-surface-variant">{subtitle}</p>}
        <div className="mt-6">{children}</div>
      </main>
      <footer className="border-t border-outline-variant px-gutter-desktop py-4 text-center text-label-md text-on-surface-variant">
        <a
          href="/about"
          target="_blank"
          rel="noreferrer noopener"
          className="transition-colors hover:text-on-surface"
        >
          {strings.about.title}
        </a>
      </footer>
    </div>
  );
}
