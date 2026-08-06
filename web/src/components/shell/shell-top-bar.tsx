import type { FormEvent } from "react";
import { Link } from "@tanstack/react-router";
import {
  Accessibility,
  Activity,
  Bell,
  LogOut,
  Maximize2,
  Sailboat,
  Search,
  Settings,
} from "lucide-react";
import { ActivityList } from "@/components/activity/activity-list";
import { Avatar } from "@/components/ui/avatar";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/dropdown-menu";
import type { ActivityEntry } from "@/lib/mock";
import { strings } from "@/lib/strings";

export interface ShellTopBarProps {
  query: string;
  onQueryChange: (value: string) => void;
  onSearch: (event: FormEvent<HTMLFormElement>) => void;
  /** Activity feed shown in the bell dropdown (already sliced to the top entries). */
  activity: ActivityEntry[];
  onMarkAllRead: () => void;
  onSignOut: () => void;
  displayName: string;
  username: string;
  easyReading: boolean;
  onToggleEasyReading: () => void;
  /** Reserved: direct jump to search results (the form submit already navigates via onSearch). */
  onNavigateSearch?: () => void;
}

/** Top bar — logo, search, activity bell, settings, profile menu (11). */
export function ShellTopBar({
  query,
  onQueryChange,
  onSearch,
  activity,
  onMarkAllRead,
  onSignOut,
  displayName,
  username,
  easyReading,
  onToggleEasyReading,
}: ShellTopBarProps) {
  return (
    <header className="fixed left-0 top-0 z-50 flex h-16 w-full items-center justify-between border-b border-outline-variant bg-surface px-gutter-mobile transition-all duration-300 md:px-gutter-desktop lg:pl-64">
      <Link to="/" className="flex items-center gap-2 lg:hidden">
        <Sailboat className="h-6 w-6 text-accent-sea-glass" aria-hidden="true" />
        <span className="text-headline-md font-headline-md font-bold text-accent-sea-glass">
          {strings.brand.name}
        </span>
      </Link>

      <div className="flex flex-1 items-center justify-end gap-6">
        <form onSubmit={onSearch} className="relative hidden w-64 sm:block" role="search">
          <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-on-surface-variant" />
          <input
            type="search"
            value={query}
            onChange={(event) => onQueryChange(event.target.value)}
            placeholder={strings.shell.searchPlaceholder}
            aria-label={strings.shell.searchLabel}
            className="w-full rounded-full border border-outline-variant bg-surface-container-high py-2 pl-10 pr-4 text-sm text-on-surface placeholder:text-on-surface-variant/60 transition-all focus:border-accent-sea-glass focus:outline-none focus:ring-1 focus:ring-accent-sea-glass"
          />
        </form>

        <div className="flex items-center gap-2">
          <DropdownMenu
            label={strings.activity.title}
            trigger={
              <span className="relative rounded-full p-2 text-on-surface-variant transition-colors hover:bg-surface-variant hover:text-primary">
                <Bell className="h-5 w-5" />
                {activity.some((entry) => entry.unread) && (
                  <span className="absolute right-1.5 top-1.5 h-2 w-2 rounded-full bg-accent-sea-glass" aria-hidden="true" />
                )}
              </span>
            }
          >
            <div className="w-80">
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
              <div className="border-t border-outline-variant/30 p-2">
                <Link
                  to="/activity"
                  className="flex w-full items-center gap-2 rounded-md px-3 py-2 text-sm text-on-surface transition-colors hover:bg-surface-container"
                >
                  <Activity className="h-4 w-4" aria-hidden="true" />
                  {strings.activity.title}
                </Link>
              </div>
            </div>
          </DropdownMenu>
          <Link
            to="/admin/settings"
            aria-label={strings.shell.nav.settings}
            className="rounded-full p-2 text-on-surface-variant transition-colors hover:bg-surface-variant hover:text-primary"
          >
            <Settings className="h-5 w-5" />
          </Link>
          <DropdownMenu
            label={strings.shell.profile.menuLabel}
            trigger={
              <span className="block h-8 w-8 overflow-hidden rounded-full border border-outline-variant">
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
            <DropdownMenuItem onSelect={onToggleEasyReading}>
              {easyReading ? <Maximize2 className="h-4 w-4" /> : <Accessibility className="h-4 w-4" />}
              {strings.errorPages.easyReading}
            </DropdownMenuItem>
          </DropdownMenu>
        </div>
      </div>
    </header>
  );
}
