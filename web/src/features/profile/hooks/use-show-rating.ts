import { useTheme } from "@/features/theming/hooks/use-theme";
import { useCurrentProfile } from "@/features/profile/hooks/use-profile";

/** Whether content-rating text may render for the current viewer. Persona policy
 *  wins over theme capabilities, and an unknown profile fails closed. */
export function useShowRating(): boolean {
  const profile = useCurrentProfile();
  const theme = useTheme();
  if (!profile) return false;
  if (profile.kind === "kid") return false;
  return theme?.capabilities.showRatingText ?? true;
}
