import { MarinerLogo, type MarinerLogoProps } from "@/components/mariner-logo/MarinerLogo";
import { MarinerLogoLight } from "@/components/mariner-logo/MarinerLogoLight";
import { useTheme } from "@/features/theming/hooks/use-theme";

/** Theme-aware brand mark: the dark-canvas logo by default, the light-canvas
 *  variant when the active package declares `color-scheme: light`. */
export function MarinerMark(props: MarinerLogoProps) {
  const theme = useTheme();
  const light = theme?.tokens["color-scheme"] === "light";
  return light ? <MarinerLogoLight {...props} /> : <MarinerLogo {...props} />;
}
