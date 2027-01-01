import { ExternalLink, Heart, Star } from "lucide-react";
import { strings } from "@/lib/strings";

const actions = [
  {
    href: "https://github.com/mariner-hq/mariner",
    icon: Star,
    title: strings.support.star,
    note: strings.support.starNote,
  },
  {
    href: "https://github.com/sponsors/mariner-hq",
    icon: Heart,
    title: strings.support.sponsor,
    note: strings.support.sponsorNote,
  },
];

export function SupportLinks() {
  return (
    <div className="mt-5 grid gap-3">
      {actions.map(({ href, icon: Icon, title, note }) => (
        <a
          key={href}
          href={href}
          target="_blank"
          rel="noopener noreferrer"
          className="flex items-center gap-4 rounded-lg border border-outline-variant/40 bg-surface-container p-4 hover:border-accent-sea-glass focus-visible:outline-accent-sea-glass"
        >
          <Icon className="size-6 shrink-0 text-accent-sea-glass" aria-hidden="true" />
          <span className="flex-1">
            <span className="block font-medium text-on-surface">{title}</span>
            <span className="block text-body-sm text-on-surface-variant">{note}</span>
          </span>
          <ExternalLink className="size-4 shrink-0" aria-hidden="true" />
        </a>
      ))}
    </div>
  );
}
