import { Trash2 } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ThemeSummary = components["schemas"]["ThemeSummaryResponse"];

/** Catalog rows for the admin Appearance page. */
export function ThemeCatalogList({
  themes,
  activating,
  onActivate,
  onDelete,
}: {
  themes: ThemeSummary[];
  activating: boolean;
  onActivate: (id: string) => void;
  onDelete: (theme: ThemeSummary) => void;
}) {
  return (
    <ul className="divide-y divide-outline-variant/20 rounded-xl border border-outline-variant/30">
      {themes.map((theme) => (
        <li
          key={theme.id}
          className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
        >
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <p className="truncate text-sm font-medium text-on-surface">{theme.name}</p>
              <Badge variant="outline">
                {theme.source === "builtin"
                  ? strings.admin.appearance.builtin
                  : strings.admin.appearance.upload}
              </Badge>
              {theme.active && (
                <Badge variant="accent">{strings.admin.appearance.active}</Badge>
              )}
            </div>
            {theme.description && (
              <p className="mt-0.5 text-xs text-on-surface-variant">{theme.description}</p>
            )}
          </div>
          <div className="flex items-center gap-2">
            {!theme.active && (
              <Button
                size="sm"
                variant="outline"
                onClick={() => onActivate(theme.id)}
                disabled={activating}
              >
                {activating
                  ? strings.admin.appearance.activating
                  : strings.admin.appearance.activate}
              </Button>
            )}
            {theme.source === "upload" && !theme.active && (
              <Button
                size="sm"
                variant="ghost"
                aria-label={strings.admin.appearance.deleteNamed(theme.name)}
                onClick={() => onDelete(theme)}
              >
                <Trash2 className="h-4 w-4" aria-hidden="true" />
              </Button>
            )}
          </div>
        </li>
      ))}
    </ul>
  );
}
