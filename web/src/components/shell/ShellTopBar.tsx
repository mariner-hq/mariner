import { memo, useState, type ReactNode } from "react";
import { Link } from "@tanstack/react-router";
import {
  Accessibility,
  Activity,
  Bell,
  ChevronDown,
  Compass,
  LogOut,
  Maximize2,
  PanelLeftClose,
  PanelLeftOpen,
  Search,
  Settings,
  User,
} from "lucide-react";
import { ActivityList } from "@/components/activity/ActivityList";
import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";
import { Avatar } from "@/components/ui/Avatar";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/DropdownMenu";
import { Popover, usePopoverClose } from "@/components/ui/Popover";
import { PartyNavIndicator } from "@/features/party/components/PartyNavIndicator";
import type { ActivityEntry } from "@/hooks/use-activity";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

export interface ShellTopBarProps {
  /** Search submit (the input state lives here — typing must not re-render the shell). */
  onSearch: (query: string) => void;
  /** Activity feed shown in the bell dropdown (already sliced to the top entries). */
  activity: ActivityEntry[];
  onMarkAllRead: () => void;
  onSignOut: () => void;
  /** Open the caller's own profile page. */
  onOpenProfile: () => void;
  /** Replay the product tour (help). */
  onReplayTour: () => void;
  displayName: string;
  /** Resolved avatar URL for the capsule (null renders initials). */
  avatarUrl?: string | null;
  username: string;
  easyReading: boolean;
  onToggleEasyReading: () => void;
  isAdmin: boolean;
  /** True when the shell renders a left rail. Persona shells use a tile nav
   *  instead, so the rail toggle and rail offsets must not appear. */
  hasRail: boolean;
  /** Desktop rail dock expanded — drives the header offset and the toggle icon. */
  railCollapsed: boolean;
  /** Collapse/expand the desktop rail (the shell owns the shared state). */
  onToggleRail: () => void;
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

/** Round glass icon trigger shared by the bell and the admin link — a fixed
 *  40×40 flex box keeps each icon pixel-centered on the same axis as the
 *  account capsule (a padded inline span would sit it on the text baseline).
 *  The wrapper button owns the accessible name, so the visuals are inert. */
function IconTrigger({ children }: { children: ReactNode }) {
  return (
    <span className="relative flex h-10 w-10 items-center justify-center rounded-full border border-transparent text-on-surface-variant transition-colors hover:border-white/10 hover:bg-white/10 hover:text-on-surface">
      {children}
    </span>
  );
}

/** Top bar — glass chrome over the content column: rail toggle, centered
 *  search, activity bell, profile capsule with the account dropdown (11).
 *  It starts at the rail's right edge on desktop and follows the dock width
 *  when the rail collapses; the glass is near-transparent (frosted blur, no
 *  solid slab) so artwork scrolls beneath it (cinema spec). */
export const ShellTopBar = memo(function ShellTopBar({
  onSearch,
  activity,
  onMarkAllRead,
  onSignOut,
  onOpenProfile,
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
}: ShellTopBarProps) {
  // Search input state is local so keystrokes only re-render this component —
  // the rail, bottom nav, and page content stay put.
  const [query, setQuery] = useState("");
  // Unread count feeds the trigger's accessible name — the dot is decorative
  // (aria-hidden), the label carries the state.
  const unreadCount = activity.filter((entry) => entry.unread).length;

  return (
    <header
      className={cn(
        "fixed right-0 top-0 z-50 flex h-16 items-center border-b border-white/10 bg-surface-container-low/30 px-gutter-mobile backdrop-blur-xl transition-left duration-300 ease-out md:px-gutter-desktop max-lg:left-0",
        !hasRail ? "lg:left-0" : railCollapsed ? "lg:left-20" : "lg:left-64",
      )}
    >
      <Link to="/" className="flex shrink-0 items-center gap-2 lg:hidden">
        <MarinerLogo size={28} aria-hidden="true" />
        <span className="text-headline-md font-headline-md font-bold text-accent-sea-glass">
          {strings.brand.name}
        </span>
      </Link>

      {/* Rail dock toggle — only where the rail exists (lg+). Hidden entirely
          for persona shells, which have no rail to collapse. */}
      {hasRail && (
        <button
          type="button"
          onClick={onToggleRail}
          aria-label={railCollapsed ? strings.shell.expandSidebar : strings.shell.collapseSidebar}
          aria-expanded={!railCollapsed}
          aria-controls="shell-rail"
          className="hidden h-10 w-10 shrink-0 items-center justify-center rounded-full border border-transparent text-on-surface-variant transition-colors hover:border-white/10 hover:bg-white/10 hover:text-on-surface lg:flex"
        >
          {railCollapsed ? (
            <PanelLeftOpen className="h-5 w-5" aria-hidden="true" />
          ) : (
            <PanelLeftClose className="h-5 w-5" aria-hidden="true" />
          )}
        </button>
      )}

      {/* Center stage — the search grows to fill the space between the left
          chrome and the account cluster, staying centered in that space at
          every breakpoint. */}
      <div className="flex min-w-0 flex-1 justify-center px-2 md:px-4">
        <form
          onSubmit={(event) => {
            event.preventDefault();
            onSearch(query);
          }}
          className="group relative hidden w-full max-w-xl sm:block"
          role="search"
        >
          {/* z-10 is load-bearing: the input's backdrop-blur and this
              button's transform both paint at z-index 0, so the
              later-in-DOM input would cover the icon and swallow the click. */}
          <button
            type="submit"
            aria-label={strings.shell.searchLabel}
            className="absolute left-0 top-1/2 z-10 flex h-10 w-10 -translate-y-1/2 items-center justify-center rounded-full text-on-surface-variant/70 transition-colors duration-200 hover:text-on-surface focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent-sea-glass group-focus-within:text-accent-sea-glass"
          >
            <Search className="h-4 w-4" aria-hidden="true" />
          </button>
          <input
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={strings.shell.searchPlaceholder}
            aria-label={strings.shell.searchLabel}
            className="h-10 w-full rounded-full border border-white/10 bg-white/5 pl-10 pr-4 text-sm text-on-surface backdrop-blur-md transition-all duration-200 placeholder:text-on-surface-variant/50 hover:border-white/25 focus:border-accent-sea-glass/70 focus:bg-white/10 focus:outline-none focus:ring-2 focus:ring-accent-sea-glass/30"
          />
        </form>
      </div>

      <div className="flex shrink-0 items-center gap-1.5 md:gap-2.5">
        {/* Help / product tour — replays the guided tour. */}
        <button
          type="button"
          onClick={onReplayTour}
          aria-label={strings.shell.nav.help}
          title={strings.shell.nav.help}
          className="flex h-10 w-10 items-center justify-center rounded-full text-on-surface-variant transition-colors hover:bg-white/10 hover:text-on-surface"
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
                <span className="absolute right-2 top-2 h-2.5 w-2.5 rounded-full bg-accent-sea-glass" aria-hidden="true" />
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
        {/* Watch-together indicator — hidden when no party is active. */}
        <PartyNavIndicator />
        {isAdmin && (
          <Link
            to="/admin"
            aria-label={strings.shell.nav.settings}
            className="flex h-10 w-10 items-center justify-center rounded-full text-on-surface-variant transition-colors hover:bg-white/10 hover:text-on-surface"
          >
            <Settings className="h-5 w-5" />
          </Link>
        )}
        <DropdownMenu
          label={strings.shell.profile.menuLabel}
          trigger={
            // Account capsule: avatar + display name + chevron. The wrapper
            // button owns the accessible name; the capsule is presentational.
            <span className="flex h-10 items-center gap-2 rounded-full border border-white/10 bg-white/5 py-1 pl-1 pr-2.5 text-on-surface backdrop-blur-md transition-colors hover:border-white/20 hover:bg-white/10 md:pr-3.5">
              <Avatar name={displayName} src={avatarUrl} size="sm" className="h-7 w-7 rounded-full border-0 md:h-8 md:w-8" />
              <span className="hidden max-w-36 truncate text-sm font-medium md:block">{displayName}</span>
              <ChevronDown className="hidden h-4 w-4 text-on-surface-variant md:block" aria-hidden="true" />
            </span>
          }
        >
          <div className="px-3 py-2">
            <p className="text-sm font-medium text-on-surface">{displayName}</p>
            <p className="text-xs text-on-surface-variant">{strings.shell.atUsername(username)}</p>
          </div>
          <div className="mx-2 h-px bg-outline-variant/30" />
          <DropdownMenuItem onSelect={onOpenProfile}>
            <User className="h-4 w-4" />
            {strings.shell.profile.openProfile}
          </DropdownMenuItem>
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
    </header>
  );
});
