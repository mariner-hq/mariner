import { memo, useState } from "react";
import { Link } from "@tanstack/react-router";
import {
  Accessibility,
  Activity,
  Bell,
  LogOut,
  Maximize2,
  Search,
  Settings,
} from "lucide-react";
import { ActivityList } from "@/components/activity/ActivityList";
import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";
import { Avatar } from "@/components/ui/Avatar";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/DropdownMenu";
import { Popover, usePopoverClose } from "@/components/ui/Popover";
import type { ActivityEntry } from "@/hooks/use-activity";
import { strings } from "@/lib/strings";

export interface ShellTopBarProps {
  /** Search submit (the input state lives here — typing must not re-render the shell). */
  onSearch: (query: string) => void;
  /** Activity feed shown in the bell dropdown (already sliced to the top entries). */
  activity: ActivityEntry[];
  onMarkAllRead: () => void;
  onSignOut: () => void;
  displayName: string;
  username: string;
  easyReading: boolean;
  onToggleEasyReading: () => void;
}

/** "View all activity" row — closes the popover before navigating. */
function ActivityLink() {
  const popover = usePopoverClose();
  return (
    <div className="border-t border-outline-variant/30 p-2">
      <Link
        to="/activity"
        onClick={() => popover?.close()}
        className="flex w-full items-center gap-2 rounded-md px-3 py-2 text-sm text-on-surface transition-colors hover:bg-surface-container"
      >
        <Activity className="h-4 w-4" aria-hidden="true" />
        {strings.activity.title}
      </Link>
    </div>
  );
}

/** Top bar — logo, search, activity bell, settings, profile menu (11). */
export const ShellTopBar = memo(function ShellTopBar({
  onSearch,
  activity,
  onMarkAllRead,
  onSignOut,
  displayName,
  username,
  easyReading,
  onToggleEasyReading,
}: ShellTopBarProps) {
  // Search input state is local so keystrokes only re-render this component —
  // the rail, bottom nav, and page content stay put.
  const [query, setQuery] = useState("");
  // Unread count feeds the trigger's accessible name — the dot is decorative
  // (aria-hidden), the label carries the state (ADR-049: no color-only meaning).
  const unreadCount = activity.filter((entry) => entry.unread).length;

  return (
    <header className="fixed left-0 top-0 z-50 flex h-16 w-full items-center justify-between border-b border-outline-variant bg-surface-container-high px-gutter-mobile transition-all duration-300 md:px-gutter-desktop lg:pl-64">
      <Link to="/" className="flex items-center gap-2 lg:hidden">
        <MarinerLogo size={28} aria-hidden="true" />
        <span className="text-headline-md font-headline-md font-bold text-accent-sea-glass">
          {strings.brand.name}
        </span>
      </Link>

      <div className="flex flex-1 items-center justify-end gap-6">
        <form
          onSubmit={(event) => {
            event.preventDefault();
            onSearch(query);
          }}
          className="relative hidden w-64 sm:block"
          role="search"
        >
          <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-on-surface-variant" />
          <input
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={strings.shell.searchPlaceholder}
            aria-label={strings.shell.searchLabel}
            className="w-full rounded-full border border-outline-variant bg-surface-container py-2 pl-10 pr-4 text-sm text-on-surface placeholder:text-on-surface-variant/60 transition-all focus:border-accent-sea-glass focus:outline-none focus:ring-1 focus:ring-accent-sea-glass"
          />
        </form>

        <div className="flex items-center gap-2">
          <Popover
            label={unreadCount > 0 ? strings.activity.unreadCount(unreadCount) : strings.activity.title}
            contentClassName="w-80"
            trigger={
              // Fixed 9×9 flex box so the bell icon is pixel-centered on the
              // same axis as the settings button and the profile avatar — a
              // padded inline span would sit the icon on the text baseline
              // and misalign it against the avatar.
              <span className="relative flex h-9 w-9 items-center justify-center rounded-full text-on-surface-variant transition-colors hover:bg-surface-variant hover:text-primary">
                <Bell className="h-5 w-5" />
                {activity.some((entry) => entry.unread) && (
                  <span className="absolute right-1.5 top-1.5 h-2 w-2 rounded-full bg-accent-sea-glass" aria-hidden="true" />
                )}
              </span>
            }
          >
            <div className="flex items-center justify-between px-4 py-2.5">
              <span className="text-sm font-medium text-on-surface">{strings.activity.recent}</span>
              <button
                type="button"
                onClick={onMarkAllRead}
                className="text-label-md text-accent-sea-glass transition-colors hover:text-accent-sea-glass/80"
              >
                {strings.activity.markAllRead}
              </button>
            </div>
            <ActivityList entries={activity} showHeader={false} />
            <ActivityLink />
          </Popover>
          <Link
            to="/admin"
            aria-label={strings.shell.nav.settings}
            className="flex h-9 w-9 items-center justify-center rounded-full text-on-surface-variant transition-colors hover:bg-surface-variant hover:text-primary"
          >
            <Settings className="h-5 w-5" />
          </Link>
          <DropdownMenu
            label={strings.shell.profile.menuLabel}
            trigger={
              <span className="block h-9 w-9 overflow-hidden rounded-full border border-outline-variant">
                <Avatar name={displayName} size="sm" className="h-full w-full rounded-full border-0" />
              </span>
            }
          >
            <div className="px-3 py-2">
              <p className="text-sm font-medium text-on-surface">{displayName}</p>
              <p className="text-xs text-on-surface-variant">{strings.shell.atUsername(username)}</p>
            </div>
            <div className="mx-2 h-px bg-outline-variant/30" />
            <DropdownMenuItem onSelect={onSignOut} destructive>
              <LogOut className="h-4 w-4" />
              {strings.shell.profile.signOut}
            </DropdownMenuItem>
            <DropdownMenuItem onSelect={onToggleEasyReading} checked={easyReading}>
              {easyReading ? <Maximize2 className="h-4 w-4" /> : <Accessibility className="h-4 w-4" />}
              {strings.errorPages.easyReading}
            </DropdownMenuItem>
          </DropdownMenu>
        </div>
      </div>
    </header>
  );
});
