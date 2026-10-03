import { useCurrentProfile } from "@/features/profile/hooks/use-profile";
import { asPersonaKind, type PersonaKind } from "@/features/personas/lib/persona";

/** The signed-in profile's persona (defaults to standard before it loads). */
export function usePersona(): PersonaKind {
  return asPersonaKind(useCurrentProfile()?.kind);
}
