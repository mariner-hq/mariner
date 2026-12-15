import { Avatar } from "@/components/ui/Avatar";
import { capitalizeName } from "@/lib/format";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import type { components } from "@/types/api";

type PersonResponse = components["schemas"]["PersonResponse"];

export interface PersonCardProps {
  person: PersonResponse;
  onClick?: () => void;
  className?: string;
}

/** A person cell — headshot, name, credit count; the whole card opens the
 *  person page, mirroring PosterCard's interaction. */
export function PersonCard({ person, onClick, className }: PersonCardProps) {
  const name = capitalizeName(person.name);
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={strings.detail.openPerson(name)}
      className={cn(
        "group flex w-full cursor-pointer flex-col items-center rounded-2xl border chrome-border bg-surface-container/60 px-3 py-6 text-center transition-colors hover:bg-surface-container-high",
        className,
      )}
    >
      <Avatar
        name={name}
        src={person.headshot_url}
        size="xl"
        className="size-28 shadow-lg transition-transform duration-150 motion-allowed:group-hover:-translate-y-1 motion-allowed:group-focus-visible:-translate-y-1"
      />
      <h3 className="mt-4 max-w-full truncate text-body-lg font-semibold tracking-tight text-on-surface transition-colors group-hover:text-accent-sea-glass">
        {name}
      </h3>
      <p className="mt-0.5 text-label-md text-on-surface-variant">{strings.person.credits(person.credit_count)}</p>
    </button>
  );
}
