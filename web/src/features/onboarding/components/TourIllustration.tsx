import { Accessibility, Bell, CircleHelp, Play, Search, User, Users } from "lucide-react";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { TourStep } from "../lib/tour-steps";

const highlight = "ring-2 ring-accent-sea-glass ring-offset-2 ring-offset-surface-container-low";
const menu = [
  { icon: User, label: strings.shell.profile.openProfile },
  { icon: CircleHelp, label: strings.shell.nav.help },
  { icon: Accessibility, label: strings.errorPages.easyReading },
];

/** A static map of the desktop shell. Only the tour controls receive focus. */
export function TourIllustration({ variant }: { variant: TourStep["key"] }) {
  return (
    <div
      aria-hidden="true"
      className="pointer-events-none select-none overflow-hidden rounded-xl border border-outline-variant/40 bg-surface-container-low text-[11px] text-on-surface-variant"
    >
      <div className="flex items-center gap-4 border-b border-outline-variant/30 px-4 py-3">
        <MarinerMark size={20} aria-hidden="true" />
        <span className="border-b-2 border-accent-sea-glass">{strings.shell.nav.home}</span>
        <span className={cn("flex gap-3 rounded px-1 py-0.5", variant === "browse" && highlight)}>
          <span>{strings.libraryTypes.movie}</span>
          <span>{strings.libraryTypes.tv}</span>
        </span>
        <span className="hidden sm:block">{strings.shell.nav.collections}</span>
        <Search className={cn("ms-auto size-4 rounded-full", variant === "search" && highlight)} />
        <Bell className="size-4" />
        <User className={cn("size-5 rounded-full bg-surface-container-highest p-0.5", variant === "profile" && highlight)} />
      </div>
      <div className="relative space-y-4 p-4">
        <div className={cn("grid h-24 grid-cols-[3fr_2fr] gap-3", variant === "profile" && "opacity-30")}>
          <div className={cn("flex items-end gap-2 rounded-lg bg-surface-container-highest p-3", variant === "welcome" && highlight)}>
            <Play className="size-4" />
            {strings.home.continueWatching}
          </div>
          <div className={cn("flex items-end gap-2 rounded-lg bg-surface-container-highest p-3", variant === "room" && highlight)}>
            <Users className="size-4" />
            {strings.home.watchTogether}
          </div>
        </div>
        <div className="flex gap-2">
          {["w-3/4", "w-3/5", "w-4/5", "w-2/3"].map((width) => (
            <div key={width} className="flex-1 space-y-2">
              <div className="h-14 rounded-md bg-on-surface-variant/10" />
              <div className={cn("h-1.5 rounded-full bg-on-surface-variant/20", width)} />
            </div>
          ))}
        </div>
        {variant === "profile" && (
          <div className="absolute end-3 top-1 w-44 space-y-3 rounded-lg border chrome-border bg-surface-container-high p-4">
            {menu.map(({ icon: Icon, label }) => (
              <div key={label} className="flex items-center gap-2">
                <Icon className="size-3" />{label}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
