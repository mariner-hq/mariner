import { useNavigate } from "@tanstack/react-router";
import { Badge } from "@/components/ui/Badge";
import { DEFAULT_BROWSE_SEARCH } from "@/lib/browse-search";
import { genreLabel } from "@/lib/format";
import { strings } from "@/lib/strings";

/** Genre chips under the hero title, shared by the movie/episode/show/season heroes. Rendered bare
 *  so each chip is a direct child of the hero's chips row and stays aligned with siblings. */
export function GenreChips({ genres }: { genres: Array<{ id: string; key: string; name: string }> }) {
  const navigate = useNavigate();
  if (genres.length === 0) return null;
  return (
    <>
      {genres.map((genre) => (
        <button
          key={genre.id}
          type="button"
          aria-label={strings.detail.openGenre(genreLabel(genre.key, genre.name))}
          onClick={() => void navigate({ to: "/genre/$id", params: { id: genre.id }, search: DEFAULT_BROWSE_SEARCH })}
          className="inline-flex transition-opacity hover:opacity-80"
        >
          <Badge variant="muted" className="pointer-events-none">
            {genreLabel(genre.key, genre.name)}
          </Badge>
        </button>
      ))}
    </>
  );
}
