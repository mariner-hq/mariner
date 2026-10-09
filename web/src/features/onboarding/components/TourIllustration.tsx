import { Bell, Home, Play, Search, User } from "lucide-react";
import { cn } from "@/lib/utils";

export type TourIllustrationVariant =
  | "welcome"
  | "browse"
  | "search"
  | "navigate"
  | "profile";

/** The highlight ring applied to the region the current step talks about. */
const RING = "ring-2 ring-accent-sea-glass ring-offset-2 ring-offset-surface-container-low";

/** Grey filler bar for faux text. */
function Bar({ className }: { className?: string }) {
  return <span className={cn("block h-1.5 rounded-full bg-on-surface-variant/25", className)} />;
}

function Poster({ className }: { className?: string }) {
  return <span className={cn("block rounded-md bg-on-surface-variant/15", className)} />;
}

/** Faux top bar shared by the mock; `focus` highlights search or the account. */
function TopBar({ focus }: { focus?: "search" | "profile" }) {
  return (
    <div className="flex items-center gap-2 border-b border-outline-variant/30 px-3 py-2">
      <span className="h-4 w-4 shrink-0 rounded-full bg-accent-sea-glass/70" />
      <div
        className={cn(
          "hidden h-5 w-28 items-center gap-1.5 rounded-full border border-outline-variant/50 bg-white/5 px-2 sm:flex",
          focus === "search" && RING,
        )}
      >
        <Search className="h-2.5 w-2.5 text-on-surface-variant/60" aria-hidden="true" />
        <Bar className="w-12" />
      </div>
      <div className="ml-auto flex items-center gap-2">
        <Bell className="h-3 w-3 text-on-surface-variant/50" aria-hidden="true" />
        <span className={cn("h-4 w-4 rounded-full bg-on-surface-variant/30", focus === "profile" && RING)} />
      </div>
    </div>
  );
}

/** Faux desktop rail (hidden on small mock widths). */
function Rail({ focus }: { focus?: boolean }) {
  const rows = [Home, Play, Search, User];
  return (
    <div className={cn("hidden w-20 shrink-0 flex-col gap-1.5 border-r border-outline-variant/30 p-2 sm:flex", focus && RING, "rounded-md")}>
      {rows.map((Icon, index) => (
        <div
          key={index}
          className={cn("flex items-center gap-2 rounded-md px-2 py-1.5", index === 0 && "bg-accent-sea-glass/15")}
        >
          <Icon className={cn("h-3 w-3", index === 0 ? "text-accent-sea-glass" : "text-on-surface-variant/40")} aria-hidden="true" />
          <Bar className="w-8" />
        </div>
      ))}
    </div>
  );
}

function Rows({ count = 4 }: { count?: number }) {
  return (
    <div className="flex gap-2">
      {Array.from({ length: count }).map((_, index) => (
        <div key={index} className="flex-1 space-y-1.5">
          <Poster className="aspect-[2/3] w-full" />
          <Bar className="w-4/5" />
          <Bar className="w-2/5" />
        </div>
      ))}
    </div>
  );
}

function Body({ variant }: { variant: TourIllustrationVariant }) {
  if (variant === "search") {
    return (
      <div className="space-y-3 p-3">
        <div className={cn("flex h-8 items-center gap-2 rounded-full border border-outline-variant/50 bg-white/5 px-3", RING)}>
          <Search className="h-3.5 w-3.5 text-accent-sea-glass" aria-hidden="true" />
          <Bar className="w-24" />
        </div>
        <div className="space-y-2">
          {[0, 1, 2].map((index) => (
            <div key={index} className="flex items-center gap-2 rounded-lg border border-outline-variant/30 bg-surface-container p-2">
              <Poster className="h-8 w-6" />
              <div className="flex-1 space-y-1.5">
                <Bar className="w-1/2" />
                <Bar className="w-1/4" />
              </div>
            </div>
          ))}
        </div>
      </div>
    );
  }

  if (variant === "profile") {
    return (
      <div className="flex flex-1 justify-end p-3">
        <div className={cn("w-44 space-y-1.5 rounded-lg border border-outline-variant/40 bg-surface-container-high p-2 shadow-lg", RING)}>
          <Bar className="mb-2 w-20" />
          <div className="h-px bg-outline-variant/30" />
          <div className="flex items-center gap-2 px-1 py-1">
            <User className="h-3 w-3 text-on-surface-variant/60" aria-hidden="true" />
            <Bar className="w-16" />
          </div>
          <div className="flex items-center gap-2 px-1 py-1">
            <Home className="h-3 w-3 text-on-surface-variant/60" aria-hidden="true" />
            <Bar className="w-12" />
          </div>
        </div>
      </div>
    );
  }

  // welcome / browse / navigate share the app skeleton.
  return (
    <div className="flex flex-1 gap-2 p-3">
      <Rail focus={variant === "navigate"} />
      <div className="min-w-0 flex-1 space-y-3">
        <div
          className={cn(
            "relative flex h-24 items-center justify-center rounded-lg bg-gradient-to-br from-accent-sea-glass/25 to-surface-container-highest",
            variant === "browse" && RING,
          )}
        >
          {variant === "browse" && (
            <span className="flex h-8 w-8 items-center justify-center rounded-full bg-accent-sea-glass text-on-primary">
              <Play className="h-3.5 w-3.5" aria-hidden="true" />
            </span>
          )}
        </div>
        <Rows />
      </div>
    </div>
  );
}

/**
 * A self-contained illustration of the app for a tour step. It is a decorative
 * mock — no live data and no real DOM anchoring — so the tour works even on an
 * empty library and never fights the app's layout.
 */
export function TourIllustration({ variant }: { variant: TourIllustrationVariant }) {
  return (
    <div
      aria-hidden="true"
      className="relative w-full overflow-hidden rounded-xl border border-outline-variant/40 bg-surface-container-low"
    >
      <TopBar focus={variant === "search" ? "search" : variant === "profile" ? "profile" : undefined} />
      <div className="flex min-h-[9rem]">
        <Body variant={variant} />
      </div>
    </div>
  );
}
