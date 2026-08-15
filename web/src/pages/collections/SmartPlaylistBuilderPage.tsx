import { useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Plus, Sparkles, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { FIELD_INPUT_CLASSES } from "@/lib/constants";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

interface Rule {
  id: string;
  field: string;
  operator: string;
  value: string;
}

/** Stable per-row ids — the rule list is add/remove by design, so index keys
 *  would reuse DOM and misbehave on removal (ADR-053). The seed makes ids
 *  unique across HMR (a plain counter would restart and collide). */
const RULE_ID_SEED = Math.random().toString(36).slice(2, 8);
let nextRuleId = 0;
function makeRule(): Rule {
  nextRuleId += 1;
  return { id: `rule-${RULE_ID_SEED}-${nextRuleId}`, field: strings.collections.ruleFields[0], operator: strings.collections.ruleOperators[0], value: "" };
}

/** Smart playlist rule builder — Match all/any + rule rows (08). */
export function SmartPlaylistBuilderPage() {
  const navigate = useNavigate();
  const [match, setMatch] = useState<"all" | "any">("all");
  const [rules, setRules] = useState<Rule[]>([makeRule()]);

  function updateRule(index: number, patch: Partial<Rule>) {
    setRules((current) => current.map((rule, i) => (i === index ? { ...rule, ...patch } : rule)));
  }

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
            <div key={rule.id} className="flex flex-wrap items-center gap-2">
              <select
                aria-label={strings.collections.ruleField(index + 1)}
                value={rule.field}
                onChange={(event) => updateRule(index, { field: event.target.value })}
                className={FIELD_INPUT_CLASSES}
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
                className={FIELD_INPUT_CLASSES}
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
                className={cn(FIELD_INPUT_CLASSES, "min-w-40 flex-1")}
              />
              <button
                type="button"
                aria-label={strings.collections.removeRule(index + 1)}
                onClick={() => setRules((current) => current.filter((item) => item.id !== rule.id))}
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
          onClick={() => setRules((current) => [...current, makeRule()])}
          className="mt-4 flex items-center gap-2 text-sm text-accent-sea-glass transition-colors hover:text-accent-sea-glass/80"
        >
          <Plus className="h-4 w-4" aria-hidden="true" />
          {strings.collections.addRule}
        </button>
      </section>

      <div className="mt-6 flex justify-end gap-3">
        <Button variant="ghost" onClick={() => void navigate({ to: "/collections" })}>
          {strings.collections.back}
        </Button>
        <Button variant="accent" onClick={() => void navigate({ to: "/collections" })}>
          {strings.collections.savePlaylist}
        </Button>
      </div>
    </div>
  );
}
