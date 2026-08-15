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

/** A person cell — headshot, name, credit count. The whole card opens the
 *  person page, mirroring PosterCard's grid-cell interaction. */
export function PersonCard({ person, onClick, className }: PersonCardProps) {
  const name = capitalizeName(person.name);
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={strings.detail.openPerson(name)}
      className={cn(
        "group flex w-full cursor-pointer flex-col items-center text-center focus-visible:outline-none",
        className,
      )}
    >
      <Avatar
        name={name}
        src={person.headshot_url}
        size="xl"
        className="transition-transform duration-200 group-hover:-translate-y-0.5 group-focus-visible:-translate-y-0.5"
      />
      <h3 className="mt-3 truncate text-body-md font-medium text-on-surface transition-colors group-hover:text-accent-sea-glass">
        {name}
      </h3>
      <p className="mt-0.5 text-label-md text-on-surface-variant">{strings.person.credits(person.credit_count)}</p>
    </button>
  );
}
