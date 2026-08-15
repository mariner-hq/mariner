import { memo } from "react";
import { Shield } from "lucide-react";
import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";
import { PRIMARY_NAV, RailLink } from "@/components/shell/ShellNav";
import { strings } from "@/lib/strings";

/** Desktop left rail — brand block + PRIMARY_NAV + admin group (11). */
export const ShellRail = memo(function ShellRail({ isAdmin }: { isAdmin: boolean }) {
  return (
    <nav className="fixed bottom-0 left-0 top-16 z-40 hidden w-64 flex-col border-r border-outline-variant bg-surface-container-high py-margin-main lg:flex">
      <div className="mb-8 px-gutter-desktop">
        <h1 className="flex items-center gap-2 text-headline-md font-headline-md text-accent-sea-glass">
          <MarinerLogo size={32} aria-hidden="true" />
          {strings.brand.name}
        </h1>
        <p className="mt-1 text-label-md opacity-70 text-on-surface-variant">{strings.brand.tagline}</p>
      </div>
      <div className="flex-1 space-y-2 px-4">
        {PRIMARY_NAV.map((item) => (
          <RailLink key={item.to} {...item} />
        ))}
      </div>
      {isAdmin && (
        <div className="mt-auto px-4">
          <div className="mx-2 mb-4 h-px bg-outline-variant/30" />
          <RailLink to="/admin" label={strings.shell.nav.admin} icon={Shield} />
        </div>
      )}
    </nav>
  );
});
