import { MarinerLogo, type MarinerLogoProps } from "@/components/mariner-logo/MarinerLogo";
import { MarinerLogoLight } from "@/components/mariner-logo/MarinerLogoLight";
import { useTheme } from "@/features/theming/hooks/use-theme";

/** Theme-aware brand mark: the light variant when the package declares `color-scheme: light`. */
export function MarinerMark(props: MarinerLogoProps) {
  const theme = useTheme();
  const light = theme?.tokens["color-scheme"] === "light";
  return light ? <MarinerLogoLight {...props} /> : <MarinerLogo {...props} />;
}
