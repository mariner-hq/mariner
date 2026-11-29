import { useTheme } from "@/features/theming/hooks/use-theme";
import { useCurrentProfile } from "@/features/profile/hooks/use-profile";

/** Whether content-rating text may render for the current viewer.
 *
 *  Persona policy is authoritative: a `kid` profile never sees rating text,
 *  even when the selected theme's capabilities say otherwise. Until the
 *  session profile is known we fail closed, so a failed/slow boot payload can
 *  never turn the policy off. */
export function useShowRating(): boolean {
  const profile = useCurrentProfile();
  const theme = useTheme();
  if (!profile) return false;
  if (profile.kind === "kid") return false;
  return theme?.capabilities.showRatingText ?? true;
}
