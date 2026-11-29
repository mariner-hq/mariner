/* eslint-disable react/no-array-index-key -- static illustration rows */
import type { ReactNode } from "react";
import { Accessibility, Bell, Film, Heart, Home, Library, LogOut, Search, Tags, User } from "lucide-react";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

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

/** The real primary-nav icons, in order — so the mock rail matches the app. */
const RAIL_ICONS = [Home, Film, Tags, Library, Heart] as const;

/** Faux top bar matching the shell: real logo left, centred search, actions
 *  right. `focus="profile"` highlights the account avatar. */
function TopBar({ focus }: { focus?: "profile" }) {
  return (
    <div className="flex items-center gap-2 border-b border-outline-variant/30 px-3 py-2">
      <MarinerMark size={18} aria-hidden="true" className="shrink-0" />
      <div className="flex min-w-0 flex-1 justify-center px-2">
        <div className="hidden h-5 w-32 items-center gap-1.5 rounded-full border border-outline-variant/50 chrome-surface px-2 sm:flex">
          <Search className="h-2.5 w-2.5 text-on-surface-variant/60" aria-hidden="true" />
          <Bar className="w-16" />
        </div>
      </div>
      <div className="flex shrink-0 items-center gap-2">
        <Bell className="h-3 w-3 text-on-surface-variant/50" aria-hidden="true" />
        <span className={cn("h-4 w-4 rounded-full bg-on-surface-variant/30", focus === "profile" && RING)} />
      </div>
    </div>
  );
}

/** Faux desktop rail using the app's real nav icons. */
function Rail({ focus }: { focus?: boolean }) {
  return (
    <div
      className={cn(
        "hidden w-20 shrink-0 flex-col gap-1.5 rounded-md border-r border-outline-variant/30 p-2 sm:flex",
        focus && RING,
      )}
    >
      {RAIL_ICONS.map((Icon, index) => (
                <div
          key={index}
          className={cn("flex items-center gap-2 rounded-md px-2 py-1.5", index === 0 && "bg-accent-sea-glass/15")}
        >
          <Icon
            className={cn("h-3 w-3", index === 0 ? "text-accent-sea-glass" : "text-on-surface-variant/40")}
            aria-hidden="true"
          />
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

/** One row of the faux account dropdown — real icon + real label. */
function MenuItem({ icon: Icon, children }: { icon: typeof User; children: ReactNode }) {
  return (
    <div className="flex items-center gap-2 rounded-md px-2 py-1.5 text-[11px] text-on-surface">
      <Icon className="h-3 w-3 shrink-0 text-on-surface-variant" aria-hidden="true" />
      <span>{children}</span>
    </div>
  );
}

/** Faux account dropdown matching the shell capsule menu. */
function ProfileMenu() {
  return (
    <div className={cn("w-48 rounded-lg border border-outline-variant bg-surface-container-high p-1.5 shadow-2xl", RING)}>
      <div className="space-y-1.5 px-2 py-1.5">
        <Bar className="w-20" />
        <Bar className="w-12" />
      </div>
      <div className="my-1 h-px bg-outline-variant/30" />
      <MenuItem icon={User}>{strings.shell.profile.openProfile}</MenuItem>
      <MenuItem icon={LogOut}>{strings.shell.profile.signOut}</MenuItem>
      <MenuItem icon={Accessibility}>{strings.errorPages.easyReading}</MenuItem>
    </div>
  );
}

/** Full-screen quick-search palette matching the `/search` overlay. */
function SearchPalette() {
  const tabs = [
    strings.search.filterAll,
    strings.search.filterMovies,
    strings.search.filterTv,
    strings.search.filterMusic,
    strings.search.filterPeople,
  ];
  return (
    <div className="mx-auto w-full max-w-md rounded-2xl border border-outline-variant bg-surface-container-high p-4 shadow-2xl">
      <div
        className={cn(
          "flex h-9 items-center gap-2 rounded-full border border-outline-variant bg-surface-container px-3",
          RING,
        )}
      >
        <Search className="h-4 w-4 text-on-surface-variant" aria-hidden="true" />
        <Bar className="w-32" />
      </div>
      <div className="mt-3 flex flex-wrap gap-1.5">
        {tabs.map((tab, index) => (
          <span
            key={tab}
            className={cn(
              "rounded-full px-2.5 py-0.5 text-[10px] font-medium",
              index === 0 ? "bg-accent-sea-glass/15 text-accent-sea-glass" : "text-on-surface-variant/60",
            )}
          >
            {tab}
          </span>
        ))}
      </div>
      <div className="mt-3 grid grid-cols-5 gap-2">
        {Array.from({ length: 5 }).map((_, index) => (
                    <div key={index} className="space-y-1">
            <Poster className="aspect-[2/3] w-full" />
            <Bar className="w-4/5" />
          </div>
        ))}
      </div>
    </div>
  );
}

function Body({ variant }: { variant: TourIllustrationVariant }) {
  if (variant === "profile") {
    return (
      <div className="flex flex-1 justify-end p-3">
        <ProfileMenu />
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
              <PlayGlyph />
            </span>
          )}
        </div>
        <Rows />
      </div>
    </div>
  );
}

function PlayGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="h-3.5 w-3.5" fill="currentColor" aria-hidden="true">
      <path d="M8 5v14l11-7z" />
    </svg>
  );
}

/**
 * A self-contained illustration of the app for a tour step. It is a decorative
 * mock — no live data and no real DOM anchoring — so the tour works even on an
 * empty library and never fights the app's layout. The search step is drawn as
 * the full-screen quick-search overlay, not inside the app frame.
 */
export function TourIllustration({ variant }: { variant: TourIllustrationVariant }) {
  if (variant === "search") {
    return (
      <div
        aria-hidden="true"
        className="relative w-full overflow-hidden rounded-xl border border-outline-variant/40 bg-overlay-scrim p-4 pt-10"
      >
        <SearchPalette />
      </div>
    );
  }

  return (
    <div
      aria-hidden="true"
      className="relative w-full overflow-hidden rounded-xl border border-outline-variant/40 bg-surface-container-low"
    >
      <TopBar focus={variant === "profile" ? "profile" : undefined} />
      <div className="flex min-h-[11rem]">
        <Body variant={variant} />
      </div>
    </div>
  );
}
