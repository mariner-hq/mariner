import { PRIMARY_NAV } from "@/components/shell/ShellNav";
import type { PersonaKind } from "@/features/personas/lib/persona";

export type NavItem = (typeof PRIMARY_NAV)[number];

/** What a persona may see / how the shell behaves. Components read these
 *  flags instead of branching on the persona id, so rendering stays
 *  declarative and a new persona is a config, not a fork. */
export interface PersonaCapabilities {
  /** Show content-rating text in item metadata (off for kid). */
  canSeeRatingText: boolean;
  /** Nav weight: the full rail, or the simplified tile nav. */
  navDensity: "full" | "simple";
  /** Force the Easy Reading type/contrast treatment on (grandparent). */
  forcedReadingMode: boolean;
  /** Oversized tap targets (kid, grandparent). */
  largeTargets: boolean;
}

/** A shell layout variant. `layout` selects the navigation chrome; `nav`
 *  picks the destinations. No component forks on the persona id. */
export interface ShellVariant {
  id: PersonaKind;
  layout: "rail" | "tiles";
  nav: readonly NavItem[];
  capabilities: PersonaCapabilities;
}

const STANDARD_NAV: readonly NavItem[] = PRIMARY_NAV;

/** Home / Libraries / Favorites / Downloads — the simple set. */
const SIMPLE_NAV: readonly NavItem[] = PRIMARY_NAV.filter((item) =>
  ["/", "/library", "/favorites", "/downloads"].includes(item.to),
);

/** Home / Libraries / Favorites — the smallest kid-safe set. */
const KID_NAV: readonly NavItem[] = PRIMARY_NAV.filter((item) =>
  ["/", "/library", "/favorites"].includes(item.to),
);

const STANDARD_CAPABILITIES: PersonaCapabilities = {
  canSeeRatingText: true,
  navDensity: "full",
  forcedReadingMode: false,
  largeTargets: false,
};

export const SHELL_VARIANTS: Record<PersonaKind, ShellVariant> = {
  standard: {
    id: "standard",
    layout: "rail",
    nav: STANDARD_NAV,
    capabilities: STANDARD_CAPABILITIES,
  },
  grandparent: {
    id: "grandparent",
    layout: "tiles",
    nav: SIMPLE_NAV,
    capabilities: {
      canSeeRatingText: true,
      navDensity: "simple",
      forcedReadingMode: true,
      largeTargets: true,
    },
  },
  kid: {
    id: "kid",
    layout: "tiles",
    nav: KID_NAV,
    capabilities: {
      canSeeRatingText: false,
      navDensity: "simple",
      forcedReadingMode: false,
      largeTargets: true,
    },
  },
};

/** The shell variant for a persona. Callers narrow via `asPersonaKind`, which
 *  maps unknown kinds to `standard`. */
export function shellFor(kind: PersonaKind): ShellVariant {
  return SHELL_VARIANTS[kind];
}
