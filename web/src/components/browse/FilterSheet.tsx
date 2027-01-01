import { FilterGroup, FilterPopover, ToggleChip } from "@/components/browse/FilterPopover";
import { PersonPicker } from "@/components/browse/PersonPicker";
import { ProviderScoreControl } from "@/components/browse/ProviderScoreControl";
import { useGenres } from "@/hooks/use-genres";
import { useLibraries } from "@/hooks/use-libraries";
import { CONTENT_RATINGS, LIBRARY_TYPE_LABELS, LIBRARY_TYPES } from "@/lib/constants";
import { genreLabel } from "@/lib/format";
import { countryOptions, languageOptions, languageCode } from "@/lib/media-codes";
import { Select } from "@/components/ui/Select";
import { strings } from "@/lib/strings";
import { surfaces } from "@/lib/surfaces";
import {
  DEFAULT_PROVIDER_SCORE,
  filterClauses,
  setListParam,
  setNumberParam,
  setProviderScoreParam,
  setTextParam,
  toggleUnmatched,
  type FilterClause,
  type FilterField,
  type FilterParams,
} from "@/lib/browse-model";

const LIST_FIELDS = ["kind", "genre", "content_rating"] as const;

function toggleValue(values: string[], value: string): string[] {
  return values.includes(value) ? values.filter((entry) => entry !== value) : [...values, value];
}

function listValues(clauses: FilterClause[], field: FilterField): string[] {
  const clause = clauses.find((entry) => entry.field === field && entry.operator === "in");
  return clause && clause.value.type === "text_list" ? clause.value.value : [];
}

function rangeValue(clauses: FilterClause[], field: FilterField, operator: "gte" | "lte"): string {
  const clause = clauses.find((entry) => entry.field === field && entry.operator === operator);
  if (!clause) return "";
  if (clause.value.type === "number" || clause.value.type === "float") {
    return String(clause.value.value);
  }
  return "";
}

function textValue(
  clauses: FilterClause[],
  field: FilterField,
  operator: "eq" | "contains",
): string {
  const clause = clauses.find((entry) => entry.field === field && entry.operator === operator);
  return clause && clause.value.type === "text" ? clause.value.value : "";
}

function providerScoreValue(clauses: FilterClause[]): {
  provider: string;
  metric: string;
  threshold: string;
} {
  const clause = clauses.find((entry) => entry.value.type === "provider_score");
  if (clause && clause.value.type === "provider_score") {
    const { provider, metric, threshold } = clause.value.value;
    return {
      provider,
      metric,
      threshold: Number.isFinite(threshold) ? String(threshold) : "",
    };
  }
  return { ...DEFAULT_PROVIDER_SCORE, threshold: "" };
}

const TEXT_FIELDS = [
  {
    field: "company",
    operator: "contains",
    label: strings.browse.filterCompany,
    placeholder: strings.browse.filterCompanyValue,
  },
  {
    field: "network",
    operator: "contains",
    label: strings.browse.filterNetwork,
    placeholder: strings.browse.filterNetworkValue,
  },
  {
    field: "original_language",
    operator: "eq",
    label: strings.browse.filterLanguage,
    placeholder: strings.browse.filterLanguageValue,
  },
  {
    field: "country",
    operator: "eq",
    label: strings.browse.filterCountry,
    placeholder: strings.browse.filterCountryValue,
  },
] as const satisfies readonly {
  field: FilterField;
  operator: "eq" | "contains";
  label: string;
  placeholder: string;
}[];

interface FilterSheetProps {
  section?: "movie" | "tv";
  /** The clause params from the URL. */
  filters: FilterParams;
  onChange: (next: FilterParams) => void;
}

/**
 * Filter editor popover — upserts one clause per field+operator. Genre options are
 * viewer-scoped, so the picker never offers a genre with no visible content.
 */
export function FilterSheet({ filters, section, onChange }: FilterSheetProps) {
  const clauses = filterClauses(filters);
  const { data: genres = [] } = useGenres();
  const { data: available = [] } = useLibraries();
  const libraries = available.filter(({ type }) => section ? type === section : surfaces.music || type !== "music");

  function setList(field: FilterField, values: string[]) {
    onChange(setListParam(filters, field, values));
  }

  function setRange(field: FilterField, operator: "gte" | "lte", raw: string) {
    onChange(setNumberParam(filters, field, operator, raw));
  }

  function setText(field: FilterField, operator: "eq" | "contains", raw: string) {
    onChange(setTextParam(filters, field, operator, raw));
  }

  function setProviderScore(next: { provider: string; metric: string; threshold: string }) {
    onChange(setProviderScoreParam(filters, "gte", next.provider, next.metric, next.threshold));
  }

  const kinds = listValues(clauses, "kind");
  const genreIds = listValues(clauses, "genre");
  const ratings = listValues(clauses, "content_rating");
  const libraryIds = listValues(clauses, "library");
  const personIds = listValues(clauses, "person");
  const yearFrom = rangeValue(clauses, "year", "gte");
  const yearTo = rangeValue(clauses, "year", "lte");
  const ratingMin = rangeValue(clauses, "rating", "gte");
  const ratingMax = rangeValue(clauses, "rating", "lte");
  const marinerMin = rangeValue(clauses, "mariner_score", "gte");
  const marinerMax = rangeValue(clauses, "mariner_score", "lte");
  const providerScore = providerScoreValue(clauses);

  const activeCount = clauses.filter((clause) =>
    (LIST_FIELDS as readonly string[]).includes(clause.field) ||
    clause.field === "library" ||
    clause.field === "unmatched" ||
    clause.field === "person" ||
    clause.field === "provider_score" ||
    clause.field === "year" ||
    clause.field === "rating" ||
    clause.field === "mariner_score" ||
    TEXT_FIELDS.some((entry) => entry.field === clause.field && entry.operator === clause.operator),
  ).length;

  function toggleKind(value: string) {
    setList("kind", toggleValue(kinds, value));
  }

  function toggleGenre(id: string) {
    setList("genre", toggleValue(genreIds, id));
  }

  function toggleRating(value: string) {
    setList("content_rating", toggleValue(ratings, value));
  }

  function toggleLibrary(id: string) {
    setList("library", toggleValue(libraryIds, id));
  }

  return (
    <FilterPopover
      activeCount={activeCount}
      contentClassName="w-96 max-h-[72vh] overflow-y-auto p-5"
    >
      <div className="space-y-4">
        <FilterGroup label={strings.browse.filterMetadata}>
          <ToggleChip active={filters.unmatched_eq === "true"} onClick={() => onChange(toggleUnmatched(filters))}>
            {strings.browse.filterUnmatched}
          </ToggleChip>
        </FilterGroup>
        {!section && <FilterGroup label={strings.browse.filterType}>
          {LIBRARY_TYPES.filter((kind) => surfaces.music || kind !== "music").map((kind) => (
            <ToggleChip key={kind} active={kinds.includes(kind)} onClick={() => toggleKind(kind)}>
              {LIBRARY_TYPE_LABELS[kind]}
            </ToggleChip>
          ))}
        </FilterGroup>}

        <FilterGroup label={strings.browse.filterGenre}>
          {genres.length === 0 ? (
            <p className="text-label-md text-on-surface-variant">{strings.browse.noFilters}</p>
          ) : (
            genres.map((genre) => (
              <ToggleChip
                key={genre.id}
                active={genreIds.includes(genre.id)}
                onClick={() => toggleGenre(genre.id)}
              >
                {genreLabel(genre.key, genre.name)}
              </ToggleChip>
            ))
          )}
        </FilterGroup>

        <FilterGroup label={strings.browse.filterYear}>
          <RangeInputs
            fromValue={yearFrom}
            toValue={yearTo}
            fromLabel={strings.browse.rangeFrom}
            toLabel={strings.browse.rangeTo}
            onFromChange={(raw) => setRange("year", "gte", raw)}
            onToChange={(raw) => setRange("year", "lte", raw)}
          />
        </FilterGroup>

        <FilterGroup label={strings.browse.filterRating}>
          <RangeInputs
            fromValue={ratingMin}
            toValue={ratingMax}
            fromLabel={strings.browse.min}
            toLabel={strings.browse.max}
            step="0.5"
            onFromChange={(raw) => setRange("rating", "gte", raw)}
            onToChange={(raw) => setRange("rating", "lte", raw)}
          />
        </FilterGroup>

        <FilterGroup label={strings.browse.filterMarinerScore} hint={strings.browse.marinerScoreHint}>
          <RangeInputs
            fromValue={marinerMin}
            toValue={marinerMax}
            fromLabel={strings.browse.marinerScoreMin}
            toLabel={strings.browse.marinerScoreMax}
            step="5"
            onFromChange={(raw) => setRange("mariner_score", "gte", raw)}
            onToChange={(raw) => setRange("mariner_score", "lte", raw)}
          />
        </FilterGroup>

        <FilterGroup label={strings.browse.filterContentRating}>
          {CONTENT_RATINGS.map((rating) => (
            <ToggleChip
              key={rating}
              active={ratings.includes(rating)}
              onClick={() => toggleRating(rating)}
            >
              {rating}
            </ToggleChip>
          ))}
        </FilterGroup>

        <FilterGroup label={strings.browse.filterLibrary}>
          {libraries.length === 0 ? (
            <p className="text-label-md text-on-surface-variant">{strings.browse.noFilters}</p>
          ) : (
            libraries.map((library) => (
              <ToggleChip
                key={library.id}
                active={libraryIds.includes(library.id)}
                onClick={() => toggleLibrary(library.id)}
                ariaLabel={`${strings.browse.filterLibrary}: ${library.name}`}
              >
                {library.name}
              </ToggleChip>
            ))
          )}
        </FilterGroup>

        <FilterGroup label={strings.browse.filterPerson}>
          <PersonPicker
            selected={personIds}
            label={strings.browse.filterPerson}
            onChange={(ids) => setList("person", ids)}
          />
        </FilterGroup>

        <FilterGroup label={strings.browse.filterProviderScore}>
          <ProviderScoreControl value={providerScore} onChange={setProviderScore} />
        </FilterGroup>

        <FilterGroup label={strings.browse.filterMore}>
          {TEXT_FIELDS.map(({ field, operator, label, placeholder }) => (
            <label key={field} className="flex w-full flex-col gap-1 text-label-sm text-on-surface-variant">
              {label}
              {field === "original_language" || field === "country" ? (
                <Select
                  aria-label={label}
                  value={field === "country" ? textValue(clauses, field, operator).toUpperCase() : languageCode(textValue(clauses, field, operator))}
                  onChange={(event) => setText(field, operator, event.target.value)}
                  options={field === "country" ? countryOptions : languageOptions}
                  placeholder={strings.common.none}
                  className="w-full"
                />
              ) : <input
                type="text"
                aria-label={label}
                value={textValue(clauses, field, operator)}
                placeholder={placeholder}
                onChange={(event) => setText(field, operator, event.target.value)}
                className="w-full rounded-md border border-outline-variant bg-surface-container px-2 py-1.5 text-sm text-on-surface placeholder:text-on-surface-variant focus:border-accent-sea-glass focus:outline-none"
              />}
            </label>
          ))}
        </FilterGroup>
      </div>
    </FilterPopover>
  );
}

function RangeInputs({
  fromValue,
  toValue,
  fromLabel,
  toLabel,
  step = "1",
  onFromChange,
  onToChange,
}: {
  fromValue: string;
  toValue: string;
  fromLabel: string;
  toLabel: string;
  step?: string;
  onFromChange: (raw: string) => void;
  onToChange: (raw: string) => void;
}) {
  return (
    <div className="flex items-center gap-2">
      <input
        type="number"
        inputMode="numeric"
        step={step}
        value={fromValue}
        aria-label={fromLabel}
        placeholder={fromLabel}
        onChange={(event) => onFromChange(event.target.value)}
        className="w-full rounded-md border border-outline-variant bg-surface-container px-2 py-1.5 text-sm text-on-surface placeholder:text-on-surface-variant focus:border-accent-sea-glass focus:outline-none"
      />
      <span className="text-on-surface-variant" aria-hidden="true">
        –
      </span>
      <input
        type="number"
        inputMode="numeric"
        step={step}
        value={toValue}
        aria-label={toLabel}
        placeholder={toLabel}
        onChange={(event) => onToChange(event.target.value)}
        className="w-full rounded-md border border-outline-variant bg-surface-container px-2 py-1.5 text-sm text-on-surface placeholder:text-on-surface-variant focus:border-accent-sea-glass focus:outline-none"
      />
    </div>
  );
}
