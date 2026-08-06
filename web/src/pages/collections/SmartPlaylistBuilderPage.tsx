import { useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Plus, Sparkles, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

interface Rule {
  field: string;
  operator: string;
  value: string;
}

/** Smart playlist rule builder — Match all/any + rule rows (08). */
export function SmartPlaylistBuilderPage() {
  const navigate = useNavigate();
  const [match, setMatch] = useState<"all" | "any">("all");
  const [rules, setRules] = useState<Rule[]>([{ field: "Title", operator: "contains", value: "" }]);

  function updateRule(index: number, patch: Partial<Rule>) {
    setRules((current) => current.map((rule, i) => (i === index ? { ...rule, ...patch } : rule)));
  }

  const selectClasses =
    "rounded-md border border-outline-variant bg-surface-container px-3 py-2 text-sm text-on-surface focus:border-accent-sea-glass focus:outline-none";

  return (
    <div className="mx-auto max-w-2xl py-4">
      <div className="mb-8 border-b border-outline-variant/30 pb-4">
        <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.collections.newPlaylistTitle}</h1>
        <p className="mt-1 text-body-md text-on-surface-variant">{strings.collections.playlistTitle}</p>
      </div>

      <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
        <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
          <Sparkles className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
          {strings.collections.match}
        </h2>

        <div className="mt-4 flex rounded-lg border border-outline-variant bg-surface-container-high p-1">
          {(["all", "any"] as const).map((value) => {
            const active = match === value;
            return (
              <button
                key={value}
                type="button"
                aria-pressed={active}
                onClick={() => setMatch(value)}
                className={cn(
                  "flex-1 rounded-md px-4 py-2 text-sm transition-colors",
                  active ? "bg-secondary-container text-on-secondary-container" : "text-on-surface-variant hover:text-on-surface",
                )}
              >
                {value === "all" ? strings.collections.allRules : strings.collections.anyRule}
              </button>
            );
          })}
        </div>

        <div className="mt-5 space-y-3">
          {rules.map((rule, index) => (
            <div key={index} className="flex flex-wrap items-center gap-2">
              <select
                aria-label={strings.collections.ruleField(index + 1)}
                value={rule.field}
                onChange={(event) => updateRule(index, { field: event.target.value })}
                className={selectClasses}
              >
                {strings.collections.ruleFields.map((field) => (
                  <option key={field} value={field}>
                    {field}
                  </option>
                ))}
              </select>
              <select
                aria-label={strings.collections.ruleOperator(index + 1)}
                value={rule.operator}
                onChange={(event) => updateRule(index, { operator: event.target.value })}
                className={selectClasses}
              >
                {strings.collections.ruleOperators.map((operator) => (
                  <option key={operator} value={operator}>
                    {operator}
                  </option>
                ))}
              </select>
              <input
                type="text"
                aria-label={strings.collections.ruleValue(index + 1)}
                value={rule.value}
                onChange={(event) => updateRule(index, { value: event.target.value })}
                placeholder={strings.collections.valuePlaceholder}
                className="min-w-40 flex-1 rounded-md border border-outline-variant bg-surface-container px-3 py-2 text-sm text-on-surface placeholder:text-on-surface-variant/60 focus:border-accent-sea-glass focus:outline-none"
              />
              <button
                type="button"
                aria-label={strings.collections.removeRule(index + 1)}
                onClick={() => setRules((current) => current.filter((_, i) => i !== index))}
                disabled={rules.length === 1}
                className="rounded-md p-2 text-on-surface-variant transition-colors hover:text-error disabled:opacity-40"
              >
                <Trash2 className="h-4 w-4" />
              </button>
            </div>
          ))}
        </div>

        <button
          type="button"
          onClick={() => setRules((current) => [...current, { field: "Title", operator: "contains", value: "" }])}
          className="mt-4 flex items-center gap-2 text-sm text-accent-sea-glass transition-colors hover:text-accent-sea-glass/80"
        >
          <Plus className="h-4 w-4" aria-hidden="true" />
          {strings.collections.addRule}
        </button>
      </section>

      <div className="mt-6 flex justify-end gap-3">
        <Button variant="ghost" onClick={() => void navigate({ to: "/collections" })}>
          {strings.player.close}
        </Button>
        <Button variant="accent" onClick={() => void navigate({ to: "/collections" })}>
          {strings.collections.savePlaylist}
        </Button>
      </div>
    </div>
  );
}
