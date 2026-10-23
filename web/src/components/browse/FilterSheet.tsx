import { Info, SlidersHorizontal } from "lucide-react";
import { Popover } from "@/components/ui/Popover";
import { Tooltip } from "@/components/ui/Tooltip";
import { TOOLBAR_CONTROL_CLASSES } from "@/components/browse/browse-options";
import { PersonPicker } from "@/components/browse/PersonPicker";
import { ProviderScoreControl } from "@/components/browse/ProviderScoreControl";
import { useGenres } from "@/hooks/use-genres";
import { useLibraries } from "@/hooks/use-libraries";
import { CONTENT_RATINGS, LIBRARY_TYPE_LABELS, LIBRARY_TYPES } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import {
  DEFAULT_PROVIDER_SCORE,
  filterClauses,
  setListParam,
  setNumberParam,
  setProviderScoreParam,
  setTextParam,
  type FilterClause,
  type FilterField,
  type FilterParams,
} from "@/lib/browse-model";

/** The filter fields the sheet can edit; each has one clause identity. */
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

/** The per-provider score clause's editable value (provider/metric/threshold). */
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

/** The studio/origin text filters — one clause identity each. */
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
  /** The clause params from the URL. */
  filters: FilterParams;
  onChange: (next: FilterParams) => void;
}

/**
 * Compound filter editor — a Popover of typed controls that upserts one clause
 * per field+operator. Genre options come from the viewer-scoped genre list, so
 * the picker can never offer a genre with no visible content.
 */
export function FilterSheet({ filters, onChange }: FilterSheetProps) {
  const clauses = filterClauses(filters);
  const { data: genres = [] } = useGenres();
  const { data: libraries = [] } = useLibraries();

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
    <Popover
      label={strings.browse.filtersTitle}
      align="right"
      trigger={
        <span
          className={cn(
            TOOLBAR_CONTROL_CLASSES,
            activeCount > 0 &&
              "border-accent-sea-glass/60 bg-accent-sea-glass/10 text-accent-sea-glass",
          )}
        >
          <SlidersHorizontal className="h-4 w-4" aria-hidden="true" />
          {strings.browse.filters}
          {activeCount > 0 && (
            <span className="rounded-full bg-accent-sea-glass/20 px-1.5 text-label-sm">{activeCount}</span>
          )}
        </span>
      }
      contentClassName="w-80 max-h-[70vh] overflow-y-auto p-4"
    >
      <div className="space-y-4">
        <FilterGroup label={strings.browse.filterType}>
          {LIBRARY_TYPES.map((kind) => (
            <ToggleChip key={kind} active={kinds.includes(kind)} onClick={() => toggleKind(kind)}>
              {LIBRARY_TYPE_LABELS[kind]}
            </ToggleChip>
          ))}
        </FilterGroup>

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
                {genre.name}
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
              <input
                type="text"
                aria-label={label}
                value={textValue(clauses, field, operator)}
                placeholder={placeholder}
                onChange={(event) => setText(field, operator, event.target.value)}
                className="w-full rounded-md border border-outline-variant bg-surface-container px-2 py-1.5 text-sm text-on-surface placeholder:text-on-surface-variant/60 focus:border-accent-sea-glass focus:outline-none"
              />
            </label>
          ))}
        </FilterGroup>
      </div>
    </Popover>
  );
}

function FilterGroup({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: string;
  children: React.ReactNode;
}) {
  return (
    <fieldset>
      <legend className="mb-2 flex items-center gap-1 text-label-md uppercase tracking-wider text-on-surface-variant">
        {label}
        {hint && (
          <Tooltip content={hint}>
            <button
              type="button"
              aria-label={hint}
              className="text-on-surface-variant transition-colors hover:text-on-surface"
            >
              <Info className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          </Tooltip>
        )}
      </legend>
      <div className="flex flex-wrap gap-1.5">{children}</div>
    </fieldset>
  );
}

function ToggleChip({
  active,
  onClick,
  ariaLabel,
  children,
}: {
  active: boolean;
  onClick: () => void;
  ariaLabel?: string;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      aria-pressed={active}
      aria-label={ariaLabel}
      onClick={onClick}
      className={cn(
        "rounded-full border px-2.5 py-1 text-label-md transition-colors",
        active
          ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
          : "border-outline-variant text-on-surface-variant hover:text-on-surface",
      )}
    >
      {children}
    </button>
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
        className="w-full rounded-md border border-outline-variant bg-surface-container px-2 py-1.5 text-sm text-on-surface placeholder:text-on-surface-variant/60 focus:border-accent-sea-glass focus:outline-none"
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
        className="w-full rounded-md border border-outline-variant bg-surface-container px-2 py-1.5 text-sm text-on-surface placeholder:text-on-surface-variant/60 focus:border-accent-sea-glass focus:outline-none"
      />
    </div>
  );
}
