import { useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Plus, Sparkles } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { FIELD_INPUT_CLASSES } from "@/lib/constants";
import { useCreateSmartPlaylist } from "@/hooks/use-smart-playlists";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { RuleRowEditor } from "@/pages/collections/RuleRowEditor";
import {
  SORT_OPTIONS,
  buildRule,
  makeRule,
  type RuleRow,
} from "@/pages/collections/smart-playlist-rules";

/** Smart playlist builder — name + AND-combined rule rows (08, P8.4). The
 *  backend combines clauses with implicit AND, so there is no OR builder. */
export function SmartPlaylistBuilderPage() {
  const navigate = useNavigate();
  const createPlaylist = useCreateSmartPlaylist();
  const [name, setName] = useState("");
  const [sortOrder, setSortOrder] = useState<string>("added_desc");
  const [rules, setRules] = useState<RuleRow[]>([makeRule()]);

  function updateRule(index: number, patch: Partial<RuleRow>) {
    setRules((current) => current.map((rule, i) => (i === index ? { ...rule, ...patch } : rule)));
  }

  const invalid = name.trim().length === 0 || rules.some((rule) => rule.value.trim().length === 0);

  async function save() {
    if (invalid || createPlaylist.isPending) return;
    try {
      const created = await createPlaylist.mutateAsync({
        name: name.trim(),
        sort_order: sortOrder,
        rules: rules.map(buildRule),
      });
      void navigate({ to: "/smart-playlists/$id", params: { id: created.id } });
    } catch {
      // createPlaylist.isError renders the inline note below.
    }
  }

  return (
    <div className="mx-auto max-w-2xl py-4">
      <div className="mb-8 border-b border-outline-variant/30 pb-4">
        <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.collections.newPlaylistTitle}</h1>
      </div>

      <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
        <label htmlFor="playlist-name" className="block text-headline-md font-headline-md text-on-surface">
          {strings.collections.nameLabel}
        </label>
        <input
          id="playlist-name"
          type="text"
          value={name}
          onChange={(event) => setName(event.target.value)}
          placeholder={strings.collections.namePlaceholder}
          className={cn(FIELD_INPUT_CLASSES, "mt-2 w-full")}
        />

        <div className="mt-6 flex flex-wrap items-center justify-between gap-3">
          <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
            <Sparkles className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
            {strings.collections.allRulesAnd}
          </h2>
          <label className="flex items-center gap-2 text-sm text-on-surface-variant">
            {strings.collections.sortBy}
            <select value={sortOrder} onChange={(event) => setSortOrder(event.target.value)} className={FIELD_INPUT_CLASSES}>
              {SORT_OPTIONS.map((value) => (
                <option key={value} value={value}>
                  {strings.collections.sortOptions[value]}
                </option>
              ))}
            </select>
          </label>
        </div>

        <div className="mt-4 space-y-3">
          {rules.map((rule, index) => (
            <RuleRowEditor
              key={rule.id}
              rule={rule}
              index={index}
              onUpdate={(patch) => updateRule(index, patch)}
              onRemove={() => setRules((current) => current.filter((item) => item.id !== rule.id))}
            />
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

      {createPlaylist.isError && (
        <p role="alert" className="mt-4 text-label-md text-error">
          {strings.collections.saveFailed}
        </p>
      )}

      <div className="mt-6 flex justify-end gap-3">
        <Button variant="ghost" onClick={() => void navigate({ to: "/collections" })}>
          {strings.collections.back}
        </Button>
        <Button variant="accent" onClick={() => void save()} disabled={invalid || createPlaylist.isPending}>
          {strings.collections.savePlaylist}
        </Button>
      </div>
    </div>
  );
}
