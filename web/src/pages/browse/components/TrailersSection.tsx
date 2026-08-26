import { Play } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type TrailerSummary = components["schemas"]["TrailerSummary"];

/** A single \"Trailer\" button in the hero actions row (next to Play), opening
 *  the best stored trailer link (ADR-067 no-waste): the first official one,
 *  else the first playable one. Hidden when no trailer has a URL. */
export function TrailersSection({ trailers }: { trailers: TrailerSummary[] }) {
  const primary = trailers.find((t) => t.url && t.is_official) ?? trailers.find((t) => t.url);
  if (!primary?.url) return null;
  const url = primary.url;

  return (
    <Button
      variant="outline"
      className="gap-2"
      onClick={() => window.open(url, "_blank", "noopener,noreferrer")}
    >
      <Play className="h-4 w-4 fill-current" aria-hidden="true" />
      {strings.detail.trailer}
    </Button>
  );
}
