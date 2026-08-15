import { useState } from "react";
import { Check, CopyX, TriangleAlert } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { useDuplicates } from "@/hooks/use-admin-libraries";
import { useItem } from "@/hooks/use-items";
import { ArtImage } from "@/components/ui/ArtImage";
import type { DuplicateGroup } from "@/hooks/use-admin-libraries";
import { strings } from "@/lib/strings";

/** Poster for one duplicated item — one useItem call per component (no loop hooks). */
function DuplicateItemPoster({ id }: { id: string }) {
  const { data: item } = useItem(id);
  if (!item) return null;
  return (
    <ArtImage
      src={item.poster_url}
      alt={item.title ?? ""}
      className="h-28 w-20 rounded-md border border-outline-variant/30 object-cover"
    />
  );
}

/** Duplicate detection — same-title groups with keep/remove/merge (11). */
export function AdminDuplicatesPage() {
  const { data: duplicates = [] } = useDuplicates();
  // Editable-draft copy of the (mock) server rows: local keep/merge/remove
  // edits live here until the API swap routes them through the cache (ADR-038).
  const [groups, setGroups] = useState<DuplicateGroup[]>(duplicates);

  // The mock resolves every action the same way; each handler stays separate
  // so the real API calls (keep/merge/remove are three different endpoints)
  // land in distinct functions at the swap.
  const dismissGroup = (groupId: string) =>
    setGroups((current) => current.filter((group) => group.id !== groupId));
  const keepGroup = dismissGroup;
  const mergeGroup = dismissGroup;
  const removeGroup = dismissGroup;

  return (
    <AdminPageLayout title={strings.admin.duplicates.title} body={strings.admin.overview.duplicatesBody}>
      {groups.length === 0 ? (
        <EmptyState className="min-h-0" title={strings.admin.duplicates.empty} body={strings.admin.duplicates.emptyBody} />
      ) : (
        <div className="space-y-4">
          {groups.map((group) => (
            <div key={group.id} className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
              <div className="flex items-center gap-2">
                <TriangleAlert className="h-4 w-4 text-tertiary" aria-hidden="true" />
                <span className="text-sm text-on-surface-variant">{strings.admin.duplicates.looksSame}</span>
              </div>
              <h2 className="mt-2 text-headline-md font-headline-md text-on-surface">{group.title}</h2>
              <Badge variant="muted">{strings.admin.duplicates.matches(group.itemIds.length)}</Badge>
              <div className="mt-4 flex flex-wrap gap-3">
                {group.itemIds.map((id) => (
                  <DuplicateItemPoster key={id} id={id} />
                ))}
              </div>
              <div className="mt-5 flex gap-2">
                <Button variant="accent" size="sm" onClick={() => keepGroup(group.id)} className="gap-1.5">
                  <Check className="h-4 w-4" aria-hidden="true" />
                  {strings.admin.duplicates.keep}
                </Button>
                <Button variant="outline" size="sm" onClick={() => mergeGroup(group.id)}>
                  {strings.admin.duplicates.merge}
                </Button>
                <Button variant="destructive" size="sm" onClick={() => removeGroup(group.id)} className="gap-1.5">
                  <CopyX className="h-4 w-4" aria-hidden="true" />
                  {strings.admin.duplicates.remove}
                </Button>
              </div>
            </div>
          ))}
        </div>
      )}
    </AdminPageLayout>
  );
}
