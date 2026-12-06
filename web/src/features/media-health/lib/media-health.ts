import type { components } from "@/types/api";
import { strings } from "@/lib/strings";

export type PendingRow = components["schemas"]["PendingEnrichmentRowResponse"];
export type MetadataCandidate = components["schemas"]["MetadataCandidateResponse"];
export type EnrichmentTarget = components["schemas"]["EnrichmentTargetRequest"];
export type EnrichmentFilter = components["schemas"]["EnrichmentFilterRequest"];
export type BulkEnrichmentRequest = components["schemas"]["BulkEnrichmentRequest"];
export type MetadataProviders = components["schemas"]["MetadataProvidersResponse"];

/** The three filters the table exposes; empty means "all". */
export interface PendingFilter {
  type: "" | "movie" | "tv";
  libraryId: string;
  bucket: "" | "missing" | "needs_review" | "fallback";
}

export const EMPTY_PENDING_FILTER: PendingFilter = {
  type: "",
  libraryId: "",
  bucket: "",
};

export interface MatchDraft {
  row: PendingRow;
  provider: string;
  providerId: string;
  candidate?: MetadataCandidate;
}

export function parsePendingType(value: string): PendingFilter["type"] {
  return value === "movie" || value === "tv" ? value : "";
}

export function parsePendingBucket(value: string): PendingFilter["bucket"] {
  return value === "missing" || value === "needs_review" || value === "fallback" ? value : "";
}

export function rowKey(row: PendingRow): string {
  return `${row.kind}:${row.id}`;
}

export function rowKind(row: PendingRow): "item" | "show" {
  return row.kind === "show" ? "show" : "item";
}

export function toTarget(row: PendingRow): EnrichmentTarget {
  return { kind: rowKind(row), id: row.id };
}

/** The API filter for the active table filters; an empty filter means "all pending". */
export function toApiFilter(filter: PendingFilter): EnrichmentFilter {
  return {
    ...(filter.type ? { kind: filter.type } : {}),
    ...(filter.libraryId ? { library_id: filter.libraryId } : {}),
    ...(filter.bucket ? { bucket: filter.bucket } : {}),
  };
}

export function rowTypeLabel(row: PendingRow): string {
  return row.media_type === "tv" ? strings.admin.healthReal.typeTv : strings.admin.healthReal.typeMovie;
}

export function candidateTypeLabel(mediaType: string): string {
  if (mediaType === "movie") return strings.admin.healthReal.typeMovie;
  if (mediaType === "tv") return strings.admin.healthReal.typeTv;
  return mediaType;
}

export function bucketLabel(bucket: string): string {
  switch (bucket) {
    case "needs_review":
      return strings.admin.healthReal.bucketNeedsReview;
    case "fallback":
      return strings.admin.healthReal.bucketFallback;
    default:
      return strings.admin.healthReal.bucketMissing;
  }
}

function filenameStem(path: string): string {
  const name = path.split(/[\\/]/).pop() ?? path;
  return name
    .replace(/\.[^.]+$/, "")
    .replace(/[._]+/g, " ")
    .trim();
}

/** The table/stepper label: the matched title when there is one, otherwise a
 *  readable name inferred from the file path. */
export function displayTitle(row: PendingRow): string {
  if (row.kind === "show") return row.title;
  if (row.path && row.title === row.path) return filenameStem(row.path);
  return row.title;
}

/** The prefilled provider query: the display title (never the raw path). */
export function searchQueryForRow(row: PendingRow): string {
  return displayTitle(row);
}

export function draftsById(drafts: readonly MatchDraft[]): Map<string, MatchDraft> {
  return new Map(drafts.map((draft) => [rowKey(draft.row), draft]));
}

/** The provider preselected for a row's media type, or the first configured one. */
export function defaultProviderFor(
  row: PendingRow,
  providers: MetadataProviders | undefined,
): string {
  if (!providers || providers.names.length === 0) return "";
  const preferred =
    row.media_type === "tv" ? providers.defaults.tv : providers.defaults.movie;
  return preferred && providers.names.includes(preferred) ? preferred : providers.names[0];
}
