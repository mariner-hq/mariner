/* eslint-disable react-refresh/only-export-components -- the provider and its
   hook intentionally share one module (the hook must read the provider's
   context), matching the Easy Reading provider precedent. */
import { createContext, useContext, type ReactNode } from "react";
import type { PersonaKind } from "@/features/personas/lib/persona";
import { shellFor, type PersonaCapabilities } from "@/features/personas/lib/shells";

/** Standard capabilities — the inert default so a component rendered outside
 *  the provider (tests) behaves exactly as a standard profile. */
const DEFAULT_CAPABILITIES: PersonaCapabilities = shellFor("standard").capabilities;

const PersonaCapabilitiesContext = createContext<PersonaCapabilities>(DEFAULT_CAPABILITIES);

/** Owns the active persona's capabilities. `AppShell` mounts it once so every
 *  descendant reads the same flags. */
export function PersonaProvider({
  kind,
  children,
}: {
  kind: PersonaKind;
  children: ReactNode;
}) {
  return (
    <PersonaCapabilitiesContext.Provider value={shellFor(kind).capabilities}>
      {children}
    </PersonaCapabilitiesContext.Provider>
  );
}

/** The active persona's capability flags. */
export function usePersonaCapabilities(): PersonaCapabilities {
  return useContext(PersonaCapabilitiesContext);
}
