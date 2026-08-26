import { useState } from "react";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";
import { CAST_COLLAPSED, CREW_COLLAPSED, CreditRow, ExpandToggle } from "./ItemDetailShared";

type CastSummary = components["schemas"]["CastSummary"];
type CrewSummary = components["schemas"]["CrewSummary"];

/** Cast + crew grids for the show/season detail pages. The credits are the
 *  episode-aggregated rollup (deduped by person; crew by person+job) served by
 *  `ShowDetailResponse`/`SeasonDetailResponse` — no dedicated show-level cast
 *  tables. Rendered with the same collapse/expand + person-link behavior as
 *  the item detail page, so a huge cast never dominates the page. */
export function CreditsSection({ cast, crew }: { cast: CastSummary[]; crew: CrewSummary[] }) {
  const [castExpanded, setCastExpanded] = useState(false);
  const [crewExpanded, setCrewExpanded] = useState(false);

  if (cast.length === 0 && crew.length === 0) return null;

  const visibleCast = castExpanded ? cast : cast.slice(0, CAST_COLLAPSED);
  const visibleCrew = crewExpanded ? crew : crew.slice(0, CREW_COLLAPSED);

  return (
    <div className="mt-10 grid gap-10 md:grid-cols-2">
      {cast.length > 0 && (
        <section>
          <h2 className="text-headline-md font-headline-md text-on-surface">{strings.detail.cast}</h2>
          <ul className="mt-4 grid grid-cols-2 gap-x-4 gap-y-5 sm:grid-cols-3">
            {visibleCast.map((person) => (
              <CreditRow key={person.person_id} person={person} role={person.character_name} />
            ))}
          </ul>
          <ExpandToggle
            expanded={castExpanded}
            count={cast.length}
            limit={CAST_COLLAPSED}
            onToggle={() => setCastExpanded((value) => !value)}
          />
        </section>
      )}
      {crew.length > 0 && (
        <section>
          <h2 className="text-headline-md font-headline-md text-on-surface">{strings.detail.crew}</h2>
          <ul className="mt-4 grid grid-cols-2 gap-x-4 gap-y-5 sm:grid-cols-3">
            {visibleCrew.map((person) => (
              <CreditRow key={`${person.person_id}-${person.job}`} person={person} role={person.job} />
            ))}
          </ul>
          <ExpandToggle
            expanded={crewExpanded}
            count={crew.length}
            limit={CREW_COLLAPSED}
            onToggle={() => setCrewExpanded((value) => !value)}
          />
        </section>
      )}
    </div>
  );
}
