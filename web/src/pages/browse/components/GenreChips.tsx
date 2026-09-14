import { useNavigate } from "@tanstack/react-router";
import { Badge } from "@/components/ui/Badge";
import { DEFAULT_BROWSE_SEARCH } from "@/lib/browse-search";
import { titleCase } from "@/lib/format";
import { strings } from "@/lib/strings";

/** Genre chips under the hero title — identical structure across the
 *  movie/episode/show/season heroes. Clicking browses the genre. */
export function GenreChips({ genres }: { genres: Array<{ id: string; name: string }> }) {
  const navigate = useNavigate();
  if (genres.length === 0) return null;
  return (
    <div className="mt-3 flex flex-wrap gap-2">
      {genres.map((genre) => (
        <button
          key={genre.id}
          type="button"
          aria-label={strings.detail.openGenre(genre.name)}
          onClick={() => void navigate({ to: "/genre/$id", params: { id: genre.id }, search: DEFAULT_BROWSE_SEARCH })}
          className="transition-opacity hover:opacity-80"
        >
          <Badge variant="muted" className="pointer-events-none">
            {titleCase(genre.name)}
          </Badge>
        </button>
      ))}
    </div>
  );
}
