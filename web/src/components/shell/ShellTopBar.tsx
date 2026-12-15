import { memo, useState, type ReactNode } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import {
  Accessibility,
  Activity,
  Bell,
  Compass,
  Info,
  LogOut,
  Maximize2,
  PanelLeftClose,
  PanelLeftOpen,
  Search,
  Settings,
  User,
} from "lucide-react";
import { ActivityList } from "@/components/activity/ActivityList";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { isActive, type NavItem } from "@/components/shell/ShellNav";
import { RECENT_SORT } from "@/lib/browse-model";
import { browseSearchDefaults } from "@/lib/browse-search";
import { Avatar } from "@/components/ui/Avatar";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/DropdownMenu";
import { Popover, usePopoverClose } from "@/components/ui/Popover";
import { PartyNavIndicator } from "@/features/party/components/PartyNavIndicator";
import type { ActivityEntry } from "@/hooks/use-activity";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface ShellTopBarProps {
  /** Search submit; input state is local so typing doesn't re-render the shell. */
  onSearch: (query: string) => void;
  /** Already sliced to the top entries. */
  activity: ActivityEntry[];
  onMarkAllRead: () => void;
  onSignOut: () => void;
  onOpenProfile: () => void;
  onOpenAbout: () => void;
  onReplayTour: () => void;
  displayName: string;
  /** Null renders initials. */
  avatarUrl?: string | null;
  username: string;
  easyReading: boolean;
  onToggleEasyReading: () => void;
  isAdmin: boolean;
  hasRail: boolean;
  railCollapsed: boolean;
  onToggleRail: () => void;
  topNav?: readonly NavItem[];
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

/** Round glass icon trigger; a 40×40 flex box keeps icons centered on the account
 *  capsule's axis (a padded inline span would sit them on the text baseline). */
function IconTrigger({ children }: { children: ReactNode }) {
  return (
    <span className="relative flex size-11 items-center justify-center rounded-full border border-transparent text-on-surface-variant transition-colors chrome-hover-border chrome-hover hover:text-on-surface">
      {children}
    </span>
  );
}

/** Top bar — glass chrome over the content column: rail toggle, search, activity bell,
 *  profile capsule. It starts at the rail's right edge and follows the dock width. */
export const ShellTopBar = memo(function ShellTopBar({
  onSearch,
  activity,
  onMarkAllRead,
  onSignOut,
  onOpenProfile,
  onOpenAbout,
  onReplayTour,
  displayName,
  avatarUrl,
  username,
  easyReading,
  onToggleEasyReading,
  isAdmin,
  hasRail,
  railCollapsed,
  onToggleRail,
  topNav,
}: ShellTopBarProps) {
  // Search state is local so keystrokes only re-render this component.
  const [query, setQuery] = useState("");
  const { pathname, search: locationSearch } = useLocation();
  // Unread count feeds the trigger's accessible name; the dot itself is aria-hidden.
  const unreadCount = activity.filter((entry) => entry.unread).length;

  return (
    <header
      className={
        "shell-topbar fixed end-0 top-0 z-50 flex items-center px-gutter-mobile backdrop-blur-xl transition-left duration-300 ease-out md:px-gutter-desktop"
      }
    >
      <Link
        to="/"
        aria-label={strings.brand.name}
        className={cn("flex min-h-11 shrink-0 items-center gap-2", hasRail ? "lg:hidden" : "lg:flex")}
      >
        <MarinerMark size={34} aria-hidden="true" />
        <span className="hidden text-headline-md font-extrabold tracking-tight text-on-surface sm:inline">
          {strings.brand.name}
        </span>
      </Link>

      {hasRail && (
        <button
          type="button"
          onClick={onToggleRail}
          aria-label={railCollapsed ? strings.shell.expandSidebar : strings.shell.collapseSidebar}
          aria-expanded={!railCollapsed}
          aria-controls="shell-rail"
          className="hidden h-10 w-10 shrink-0 items-center justify-center rounded-full border border-transparent text-on-surface-variant transition-colors chrome-hover-border chrome-hover hover:text-on-surface lg:flex"
        >
          {railCollapsed ? (
            <PanelLeftOpen className="h-5 w-5" aria-hidden="true" />
          ) : (
            <PanelLeftClose className="h-5 w-5" aria-hidden="true" />
          )}
        </button>
      )}

      {topNav && (
        <nav aria-label={strings.shell.primaryNav} className="desktop-nav ms-[2vw] hidden min-w-0 flex-wrap items-center gap-x-[1.4vw] lg:flex">
          {topNav.map(({ to, label }) => to === "/library" ? (
            ["movie", "tv"].map((section) => (
              <Link
                key={section}
                to="/library"
                search={{ ...browseSearchDefaults(RECENT_SORT), library: "", section }}
                aria-current={pathname === "/library" && (locationSearch.section ?? "movie") === section ? "page" : undefined}
                data-selected={pathname === "/library" && (locationSearch.section ?? "movie") === section || undefined}
              >
                {section === "movie" ? strings.libraryTypes.movie : strings.libraryTypes.tv}
              </Link>
            ))
          ) : (
            <Link
              key={to}
              to={to}
              activeOptions={{ exact: to === "/" }}
              aria-current={isActive(pathname, to) ? "page" : undefined}
              data-selected={isActive(pathname, to) || undefined}
            >
              {label}
            </Link>
          ))}
        </nav>
      )}

      {/* Search grows to fill the space between the left chrome and the account cluster. */}
      <div className={cn("flex min-w-0 flex-1 justify-center", !topNav && "px-2 md:px-4")}>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            onSearch(query);
          }}
          className={cn("topbar-search group relative hidden w-full", !topNav && "sm:block")}
          role="search"
        >
          {/* z-10 is load-bearing: the input's backdrop-blur and the button's transform
              both paint at z-index 0, so the later input would cover the icon. */}
          <button
            type="submit"
            aria-label={strings.shell.searchLabel}
            className="absolute start-0 top-1/2 z-10 flex h-10 w-10 -translate-y-1/2 items-center justify-center rounded-full text-on-surface-variant transition-colors duration-200 hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent-sea-glass group-focus-within:text-accent-sea-glass"
          >
            <Search className="h-4 w-4" aria-hidden="true" />
          </button>
          <input
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={strings.shell.searchPlaceholder}
            aria-label={strings.shell.searchLabel}
            className="h-10 w-full rounded-full border ps-10 pe-4 text-sm text-on-surface backdrop-blur-md transition-all duration-200 placeholder:text-on-surface-variant chrome-border chrome-surface chrome-hover-border focus:border-accent-sea-glass/70 focus:outline-none focus:ring-2 focus:ring-accent-sea-glass/30"
          />
        </form>
      </div>

      <div className="flex shrink-0 items-center gap-1.5 lg:gap-0 xl:gap-2.5">
        <Link
          to="/search"
          search={{ q: "", filter: "all" }}
          aria-label={strings.shell.searchLabel}
          className={cn("flex size-11 items-center justify-center rounded-full text-on-surface-variant chrome-hover", !topNav && "sm:hidden")}
        >
          <Search className="size-5" aria-hidden="true" />
        </Link>
        <button
          type="button"
          onClick={onReplayTour}
          aria-label={strings.shell.nav.help}
          title={strings.shell.nav.help}
          className={cn("hidden size-11 items-center justify-center rounded-full text-on-surface-variant transition-colors chrome-hover hover:text-on-surface", !topNav && "sm:flex")}
        >
          <Compass className="h-5 w-5" aria-hidden="true" />
        </button>
        <Popover
          label={unreadCount > 0 ? strings.activity.unreadCount(unreadCount) : strings.activity.title}
          contentClassName="w-80"
          trigger={
            <IconTrigger>
              <Bell className="h-5 w-5" />
              {activity.some((entry) => entry.unread) && (
                <span className="absolute end-2 top-2 h-2.5 w-2.5 rounded-full bg-accent-sea-glass" aria-hidden="true" />
              )}
            </IconTrigger>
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
        <PartyNavIndicator />
        {isAdmin && (
          <Link
            to="/admin"
            aria-label={strings.shell.nav.settings}
            className="flex h-10 w-10 items-center justify-center rounded-full text-on-surface-variant transition-colors chrome-hover hover:text-on-surface"
          >
            <Settings className="h-5 w-5" />
          </Link>
        )}
        <DropdownMenu
          label={strings.shell.profile.menuLabel}
          trigger={
            // The wrapper button owns the accessible name; the capsule is presentational.
            <span className="flex size-11 items-center justify-center rounded-full text-on-surface transition-colors chrome-hover">
              <Avatar name={displayName} src={avatarUrl} size="sm" className="size-9 rounded-full border-0" />
            </span>
          }
        >
          <div className="flex w-64 max-w-full items-center gap-3 px-3 py-4">
            <Avatar name={displayName} src={avatarUrl} size="sm" className="size-11 shrink-0 rounded-full" />
            <div className="min-w-0">
              <p dir="auto" className="truncate font-semibold text-on-surface">{displayName}</p>
              <bdi dir="ltr" className="block truncate text-sm text-on-surface-variant">{strings.shell.atUsername(username)}</bdi>
            </div>
          </div>
          <div className="mx-2 mb-2 h-px bg-outline-variant/30" />
          <DropdownMenuItem onSelect={onOpenProfile}>
            <User className="h-4 w-4" />
            {strings.shell.profile.openProfile}
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={onOpenAbout}>
            <Info className="h-4 w-4" />
            {strings.about.title}
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={onReplayTour}>
            <Compass className="size-4" aria-hidden="true" />
            {strings.shell.nav.help}
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={onToggleEasyReading} checked={easyReading}>
            {easyReading ? <Maximize2 className="h-4 w-4" /> : <Accessibility className="h-4 w-4" />}
            {strings.errorPages.easyReading}
          </DropdownMenuItem>
          <div className="mx-2 my-2 h-px bg-outline-variant/30" />
          <DropdownMenuItem onSelect={onSignOut} destructive>
            <LogOut className="h-4 w-4" />
            {strings.shell.profile.signOut}
          </DropdownMenuItem>
        </DropdownMenu>
      </div>
    </header>
  );
});
