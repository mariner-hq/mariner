import { COLLECTIONS_DEFAULT_SEARCH } from "@/pages/collections/collection-sort";
import { useEffect, useMemo, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Plus, Sparkles, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { FIELD_INPUT_CLASSES } from "@/lib/constants";
import { useCreateSmartPlaylist, useSmartPlaylistPreview, useUpdateSmartPlaylist } from "@/hooks/use-smart-playlists";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { SortMenu } from "@/components/browse/SortMenu";
import { DEFAULT_BROWSE_SEARCH } from "@/lib/browse-search";
import {
  DEFAULT_SORT,
  isSortField,
  parseSortList,
  serializeSortList,
  SORT_FIELD_OPTIONS,
  sortFieldHint,
  sortFieldLabel,
  sortToken,
} from "@/lib/browse-model";
import { RuleEditor } from "./RuleEditor";
import {
  draftToFilterNode,
  emptyDraft,
  filterNodeToDraft,
  groupId,
  makeClause,
  type Conjunction,
  type RuleDraft,
} from "./smart-playlist-rules";
import type { components } from "@/types/api";

const NEW_PLAYLIST_SORT = serializeSortList([{ field: "added", direction: "desc" }]);

/** Smart playlist builder — a named filter tree (nested AND/OR groups) plus a
 *  multi-key sort and a live match count; pass `playlist` to edit (PUT). */
export function SmartPlaylistBuilderPage({
  playlist,
}: {
  playlist?: components["schemas"]["SmartPlaylistResponse"];
}) {
  const navigate = useNavigate();
  const createPlaylist = useCreateSmartPlaylist();
  const updatePlaylist = useUpdateSmartPlaylist();
  const isEdit = playlist !== undefined;
  const [name, setName] = useState(playlist?.name ?? "");
  // A stored null `sorts` means the engine default (title ascending), so edit
  // mode must start there rather than with the new-playlist convenience sort.
  const [sort, setSort] = useState(
    playlist ? (playlist.sorts ?? serializeSortList(DEFAULT_SORT)) : NEW_PLAYLIST_SORT,
  );
  const [draft, setDraft] = useState<RuleDraft>(() =>
    playlist ? filterNodeToDraft(playlist.rules) : emptyDraft(),
  );

  const filterNode = useMemo(() => draftToFilterNode(draft), [draft]);
  const sorts = useMemo(() => parseSortList(sort).map(sortToken), [sort]);

  const [previewFilter, setPreviewFilter] = useState(filterNode);
  useEffect(() => {
    const timer = setTimeout(() => setPreviewFilter(filterNode), 300);
    return () => clearTimeout(timer);
  }, [filterNode]);

  const preview = useSmartPlaylistPreview(previewFilter, sorts);

  function updateGroup(id: string, patch: Partial<{ conjunction: Conjunction; clauses: RuleDraft["groups"][number]["clauses"] }>) {
    setDraft((current) => ({
      ...current,
      groups: current.groups.map((group) => (group.id === id ? { ...group, ...patch } : group)),
    }));
  }

  const invalid = name.trim().length === 0;
  const pending = isEdit ? updatePlaylist.isPending : createPlaylist.isPending;

  async function save() {
    if (invalid || pending) return;
    try {
      if (playlist) {
        await updatePlaylist.mutateAsync({
          id: playlist.id,
          name: name.trim(),
          rules: filterNode,
          sorts,
        });
        void navigate({
          to: "/smart-playlists/$id",
          params: { id: playlist.id },
          search: DEFAULT_BROWSE_SEARCH,
        });
        return;
      }
      const created = await createPlaylist.mutateAsync({ name: name.trim(), rules: filterNode, sorts });
      void navigate({
        to: "/smart-playlists/$id",
        params: { id: created.id },
        search: DEFAULT_BROWSE_SEARCH,
      });
    } catch {
      // The mutation's isError renders the inline note below.
    }
  }

  function previewLabel(): string {
    if (preview.isError) return strings.collections.previewFailed;
    if (preview.isLoading || preview.data === undefined) return strings.collections.previewLoading;
    return strings.collections.preview(preview.data);
  }

  return (
    <div className="mx-auto max-w-6xl py-5">
      <div className="mb-8">
        <h1 className="browse-title text-on-surface">
          {isEdit ? strings.collections.editPlaylistTitle : strings.collections.newPlaylistTitle}
        </h1>
        <p className="mt-3 text-body-lg text-on-surface-variant">{strings.collections.builderHint}</p>
      </div>

      <section className="grid gap-6 lg:grid-cols-[minmax(15rem,1fr)_minmax(0,2.4fr)] lg:items-start">
        <div className="space-y-4 rounded-2xl border chrome-border bg-surface-container/85 p-6">
          <label htmlFor="playlist-name" className="block text-lg font-semibold text-on-surface">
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

          <SortMenu
            align="left"
            value={sort}
            onChange={setSort}
            fields={SORT_FIELD_OPTIONS}
            isField={isSortField}
            fieldLabel={(field) => (isSortField(field) ? sortFieldLabel(field) : field)}
            fieldHint={sortFieldHint}
            defaultField="added"
            tiebreakerField="title"
            label={strings.library.sortBy}
          />
          <span
            role="status"
            className="block border-t chrome-border pt-5 text-lg font-semibold text-on-surface tabular-nums"
          >
            {previewLabel()}
          </span>
        </div>
        <div className="min-w-0">
          <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
            <Sparkles className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
            {strings.browse.filters}
          </h2>
          <div className="mt-4 space-y-4">
            {draft.groups.map((group, groupIndex) => (
              <div key={group.id} className="rounded-2xl border chrome-border bg-surface-container/80 p-4 sm:p-6">
                <div className="mb-5 flex items-center justify-between gap-2">
                  <div role="group" aria-label={strings.collections.groupToggle(groupIndex + 1)} className="flex gap-1 rounded-xl bg-surface/75 p-1">
                    {(["and", "or"] as const).map((conjunction) => (
                      <button
                        key={conjunction}
                        type="button"
                        aria-pressed={group.conjunction === conjunction}
                        onClick={() => updateGroup(group.id, { conjunction })}
                        className={cn(
                          "min-h-10 rounded-lg px-4 py-2 text-sm font-medium transition-colors",
                          group.conjunction === conjunction
                            ? "bg-surface-container-highest text-on-surface shadow-sm"
                            : "text-on-surface-variant hover:bg-surface-container-high hover:text-on-surface",
                        )}
                      >
                        {conjunction === "and" ? strings.collections.matchAll : strings.collections.matchAny}
                      </button>
                    ))}
                  </div>
                  {draft.groups.length > 1 && (
                    <button
                      type="button"
                      aria-label={strings.collections.removeGroup}
                      onClick={() =>
                        setDraft((current) => ({
                          ...current,
                          groups: current.groups.filter((entry) => entry.id !== group.id),
                        }))
                      }
                      className="rounded-md p-1.5 text-on-surface-variant transition-colors hover:text-error"
                    >
                      <Trash2 className="h-4 w-4" aria-hidden="true" />
                    </button>
                  )}
                </div>

                <div className="space-y-3">
                  {group.clauses.map((clause, clauseIndex) => (
                    <RuleEditor
                      key={clause.id}
                      clause={clause}
                      index={clauseIndex}
                      onChange={(next) =>
                        updateGroup(group.id, {
                          clauses: group.clauses.map((entry) => (entry.id === clause.id ? next : entry)),
                        })
                      }
                      onRemove={() =>
                        updateGroup(group.id, {
                          clauses: group.clauses.filter((entry) => entry.id !== clause.id),
                        })
                      }
                    />
                  ))}
                </div>

                <button
                  type="button"
                  onClick={() => updateGroup(group.id, { clauses: [...group.clauses, makeClause()] })}
                  className="mt-4 flex min-h-11 items-center gap-2 rounded-xl px-3 text-sm font-semibold text-on-surface transition-colors hover:bg-surface-container-high"
                >
                  <Plus className="h-4 w-4" aria-hidden="true" />
                  {strings.collections.addRule}
                </button>
              </div>
            ))}
          </div>

          <button
            type="button"
            onClick={() =>
              setDraft((current) => ({
                ...current,
                groups: [...current.groups, { id: groupId(), conjunction: "and", clauses: [makeClause()] }],
              }))
            }
            className="mt-4 flex min-h-12 w-full items-center justify-center gap-2 rounded-xl border border-dashed border-outline-variant text-sm font-semibold text-on-surface-variant transition-colors hover:bg-surface-container-high"
          >
            <Plus className="h-4 w-4" aria-hidden="true" />
            {strings.collections.addGroup}
          </button>
        </div>
      </section>

      {(createPlaylist.isError || updatePlaylist.isError) && (
        <p role="alert" className="mt-4 text-label-md text-error">
          {strings.collections.saveFailed}
        </p>
      )}

      <div className="mt-8 flex justify-end gap-3 border-t chrome-border pt-6">
        <Button
          variant="ghost"
          onClick={() =>
            void navigate(
              playlist
                ? {
                    to: "/smart-playlists/$id",
                    params: { id: playlist.id },
                    search: DEFAULT_BROWSE_SEARCH,
                  }
                : { to: "/collections", search: COLLECTIONS_DEFAULT_SEARCH },
            )
          }
        >
          {strings.collections.back}
        </Button>
        <Button variant="accent" onClick={() => void save()} disabled={invalid || pending}>
          {strings.collections.savePlaylist}
        </Button>
      </div>
    </div>
  );
}
