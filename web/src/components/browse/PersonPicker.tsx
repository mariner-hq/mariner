import { useEffect, useState } from "react";
import { X } from "lucide-react";
import { usePerson, usePersonSearch } from "@/hooks/use-people";
import { FIELD_INPUT_CLASSES } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/**
 * A multi-select person control shared by every filter builder: search by name,
 * toggle matching people in and out of the selection. The stored value is a
 * list of person ids, so selected ids render as chips whose names resolve
 * lazily (the URL/builder keeps only ids).
 */
export function PersonPicker({
  selected,
  onChange,
  label,
}: {
  selected: string[];
  onChange: (ids: string[]) => void;
  label: string;
}) {
  const [query, setQuery] = useState("");
  const [debounced, setDebounced] = useState("");

  useEffect(() => {
    const timer = setTimeout(() => setDebounced(query), 300);
    return () => clearTimeout(timer);
  }, [query]);

  const { data: people = [] } = usePersonSearch(debounced);

  function toggle(id: string) {
    onChange(selected.includes(id) ? selected.filter((value) => value !== id) : [...selected, id]);
  }

  return (
    <div className="flex min-w-40 flex-1 flex-col gap-1.5">
      {selected.length > 0 && (
        <div role="group" aria-label={label} className="flex flex-wrap gap-1.5">
          {selected.map((id) => (
            <PersonChip key={id} id={id} onRemove={() => toggle(id)} />
          ))}
        </div>
      )}
      <input
        type="text"
        aria-label={label}
        value={query}
        placeholder={strings.collections.personSearchPlaceholder}
        onChange={(event) => setQuery(event.target.value)}
        className={cn(FIELD_INPUT_CLASSES, "w-full")}
      />
      {people.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {people.map((person) => {
            const active = selected.includes(person.id);
            return (
              <button
                key={person.id}
                type="button"
                aria-pressed={active}
                onClick={() => toggle(person.id)}
                className={cn(
                  "rounded-full border px-2.5 py-1 text-label-md transition-colors",
                  active
                    ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                    : "border-outline-variant text-on-surface-variant hover:text-on-surface",
                )}
              >
                {person.name}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

function PersonChip({ id, onRemove }: { id: string; onRemove: () => void }) {
  const { data: person } = usePerson(id);
  return (
    <span className="inline-flex items-center gap-1 rounded-full border border-accent-sea-glass bg-accent-sea-glass/15 px-2.5 py-1 text-label-md text-accent-sea-glass">
      {person?.name ?? id}
      <button type="button" aria-label={strings.collections.removePerson} onClick={onRemove}>
        <X className="h-3 w-3" aria-hidden="true" />
      </button>
    </span>
  );
}
