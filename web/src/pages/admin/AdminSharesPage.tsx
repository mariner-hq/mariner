import { useEffect, useState } from "react";
import { Check, Link2, Plus, Trash2, Unlink } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Select } from "@/components/ui/Select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { useLibraries } from "@/hooks/use-libraries";
import {
  useCreateShareToken,
  useDeleteShareToken,
  useLibraryShareItems,
  useRevokeShareToken,
  useShareTokens,
} from "@/hooks/use-share-tokens";
import { formatDate } from "@/lib/format";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ShareTokenResponse = components["schemas"]["ShareTokenResponse"];
type LibraryResponse = components["schemas"]["LibraryResponse"];

type TokenStatus = "active" | "expired" | "revoked";

const STATUS_VARIANT = {
  active: "accent",
  expired: "muted",
  revoked: "destructive",
} as const satisfies Record<TokenStatus, "accent" | "muted" | "destructive">;

/** Derive a token's status from its rows: revocation wins over expiry; an
 *  unrevoked token with a past `expires_at` is expired (MAR-036). */
function tokenStatus(token: ShareTokenResponse, now = Date.now()): TokenStatus {
  if (token.revoked_at != null) return "revoked";
  if (token.expires_at != null && token.expires_at * 1000 <= now) return "expired";
  return "active";
}

function statusLabel(status: TokenStatus): string {
  if (status === "active") return strings.admin.shares.active;
  if (status === "expired") return strings.admin.shares.expired;
  return strings.admin.shares.revoked;
}

/** What the token points at: the library name when it resolves against the
 *  library list, otherwise the raw id — never fabricated copy. */
function targetLabel(token: ShareTokenResponse, libraries: LibraryResponse[]): string {
  if (token.scope_type === "library") {
    return libraries.find((library) => library.id === token.library_id)?.name ?? token.library_id ?? token.token;
  }
  return token.item_id ?? token.token;
}

const SCOPE_OPTIONS = [
  { value: "library", label: strings.admin.shares.libraryScope },
  { value: "item", label: strings.admin.shares.itemScope },
] as const;
type ScopeType = (typeof SCOPE_OPTIONS)[number]["value"];

/** Narrow a raw select value to the scope union (ADR-057: validated, not cast). */
function isScope(value: string): value is ScopeType {
  return SCOPE_OPTIONS.some((option) => option.value === value);
}

const EXPIRY_OPTIONS = [
  { value: "24h", label: strings.admin.shares.hours24, seconds: 24 * 3600 },
  { value: "7d", label: strings.admin.shares.days7, seconds: 7 * 24 * 3600 },
  { value: "30d", label: strings.admin.shares.days30, seconds: 30 * 24 * 3600 },
  { value: "never", label: strings.admin.shares.never, seconds: null },
] as const;
type ExpiryValue = (typeof EXPIRY_OPTIONS)[number]["value"];

/** The share link sent to a guest — the guest UI page (token-scoped browse
 *  and stream), not the raw API endpoint. */
function shareLink(token: string): string {
  return `${window.location.origin}/share/${token}`;
}

/** Create-share dialog: scope (library/item) + target pickers backed by real
 *  library/item data + expiry chips; posts to `POST /api/v1/share-tokens` and
 *  shows the created link with a copy action. */
function CreateShareTokenDialog({
  open,
  onOpenChange,
  libraries,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  libraries: LibraryResponse[];
}) {
  const createToken = useCreateShareToken();
  const [scopeType, setScopeType] = useState<ScopeType>("library");
  const [libraryId, setLibraryId] = useState("");
  const [itemId, setItemId] = useState("");
  const [expiry, setExpiry] = useState<ExpiryValue>("never");
  const [created, setCreated] = useState<ShareTokenResponse | null>(null);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState(false);

  const { data: items = [], isPending: itemsPending } = useLibraryShareItems(scopeType === "item" ? libraryId : "");

  // Preselect the first library once the list arrives (nothing selected yet).
  useEffect(() => {
    if (!libraryId && libraries.length > 0) setLibraryId(libraries[0].id);
  }, [libraries, libraryId]);

  function reset() {
    setScopeType("library");
    setLibraryId("");
    setItemId("");
    setExpiry("never");
    setCreated(null);
    setCopied(false);
    setError(false);
  }

  const scopeId = scopeType === "library" ? libraryId : itemId;
  const canCreate = scopeId.length > 0 && !createToken.isPending;

  async function submit() {
    setError(false);
    try {
      const seconds = EXPIRY_OPTIONS.find((option) => option.value === expiry)?.seconds ?? null;
      const token = await createToken.mutateAsync({ scope_type: scopeType, scope_id: scopeId, expires_in_seconds: seconds });
      setCreated(token);
      setCopied(false);
    } catch {
      setError(true);
    }
  }

  async function copyCreated() {
    if (!created) return;
    try {
      await navigator.clipboard.writeText(shareLink(created.token));
      setCopied(true);
    } catch {
      // The link stays visible for manual copying when the clipboard is
      // unavailable or the write is rejected.
    }
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        onOpenChange(next);
        // Fresh form on every open — the created-link screen must not stick.
        if (!next) reset();
      }}
      title={strings.admin.shares.create}
    >
      {created ? (
        <div className="space-y-4">
          <p className="flex items-center gap-2 text-sm text-accent-sea-glass">
            <Check className="h-4 w-4" aria-hidden="true" />
            {strings.admin.shares.createdLink}
          </p>
          <code className="block break-all rounded-lg border border-outline-variant/40 bg-surface-container p-3 text-xs text-on-surface">
            {shareLink(created.token)}
          </code>
          <Button variant="accent" className="w-full gap-2" onClick={() => void copyCreated()}>
            <Link2 className="h-4 w-4" aria-hidden="true" />
            {copied ? strings.admin.shares.copied : strings.admin.shares.copyLink}
          </Button>
        </div>
      ) : (
        <div className="space-y-4">
          <div>
            <span className="text-sm font-medium text-on-surface">{strings.admin.shares.scope}</span>
            <Select
              aria-label={strings.admin.shares.scope}
              value={scopeType}
              onChange={(event) => {
                const value = event.target.value;
                if (isScope(value)) {
                  setScopeType(value);
                  setItemId("");
                }
              }}
              options={SCOPE_OPTIONS}
              className="mt-2 w-full"
            />
          </div>
          <div>
            <span className="text-sm font-medium text-on-surface">{strings.admin.shares.library}</span>
            <Select
              aria-label={strings.admin.shares.library}
              value={libraryId}
              onChange={(event) => {
                setLibraryId(event.target.value);
                setItemId("");
              }}
              options={libraries.map((lib) => ({ value: lib.id, label: lib.name }))}
              disabled={libraries.length === 0}
              className="mt-2 w-full"
            />
          </div>
          {scopeType === "item" && (
            <div>
              <span className="text-sm font-medium text-on-surface">{strings.admin.shares.item}</span>
              <Select
                aria-label={strings.admin.shares.item}
                value={itemId}
                onChange={(event) => setItemId(event.target.value)}
                options={items.map((item) => ({ value: item.id, label: item.title ?? item.id }))}
                placeholder={itemsPending ? strings.common.loading : strings.admin.shares.item}
                disabled={itemsPending || items.length === 0}
                className="mt-2 w-full"
              />
            </div>
          )}
          <div>
            <span className="text-sm font-medium text-on-surface">{strings.admin.shares.expiresIn}</span>
            <div className="mt-2 flex gap-2">
              {EXPIRY_OPTIONS.map((option) => {
                const active = expiry === option.value;
                return (
                  <button
                    key={option.value}
                    type="button"
                    onClick={() => setExpiry(option.value)}
                    className={cn(
                      "flex-1 rounded-md border px-3 py-2 text-sm transition-colors",
                      active
                        ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                        : "border-outline-variant text-on-surface-variant hover:text-on-surface",
                    )}
                  >
                    {option.label}
                  </button>
                );
              })}
            </div>
          </div>
          {error && (
            <p role="alert" className="text-sm text-error">
              {strings.admin.users.errorSaving}
            </p>
          )}
          <Button variant="accent" className="w-full" onClick={() => void submit()} disabled={!canCreate}>
            {strings.admin.shares.create}
          </Button>
        </div>
      )}
    </Dialog>
  );
}

/** Share-token management — list, create, revoke, delete (MAR-036). */
export function AdminSharesPage() {
  const { data: tokens = [], isPending, isError, refetch } = useShareTokens();
  const { data: libraries = [] } = useLibraries();
  const revokeShareToken = useRevokeShareToken();
  const deleteShareToken = useDeleteShareToken();
  const [createOpen, setCreateOpen] = useState(false);
  const [revokeTarget, setRevokeTarget] = useState<ShareTokenResponse | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ShareTokenResponse | null>(null);
  const [revoking, setRevoking] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [mutationError, setMutationError] = useState(false);

  const activeCount = tokens.filter((token) => tokenStatus(token) === "active").length;

  async function confirmRevoke() {
    if (!revokeTarget) return;
    setRevoking(true);
    setMutationError(false);
    try {
      await revokeShareToken.mutateAsync(revokeTarget.token);
      setRevokeTarget(null);
    } catch {
      setMutationError(true);
    } finally {
      setRevoking(false);
    }
  }

  async function confirmDelete() {
    if (!deleteTarget) return;
    setDeleting(true);
    setMutationError(false);
    try {
      await deleteShareToken.mutateAsync(deleteTarget.token);
      setDeleteTarget(null);
    } catch {
      setMutationError(true);
    } finally {
      setDeleting(false);
    }
  }

  return (
    <AdminPageLayout
      title={strings.admin.shares.title}
      body={strings.guest.sharesBody}
      subline={<p className="text-numeral-data text-accent-sea-glass">{strings.guest.active(activeCount)}</p>}
      actions={
        <Button variant="accent" onClick={() => setCreateOpen(true)} className="gap-2">
          <Plus className="h-4 w-4" aria-hidden="true" />
          {strings.admin.shares.create}
        </Button>
      }
    >
      {isPending ? (
        <PageSkeleton shape="table" />
      ) : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : tokens.length === 0 ? (
        <EmptyState title={strings.admin.shares.empty} body={strings.admin.shares.emptyBody} />
      ) : (
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>{strings.guest.target}</TableHead>
              <TableHead>{strings.guest.status}</TableHead>
              <TableHead>{strings.guest.expires}</TableHead>
              <TableHead className="text-right">{strings.guest.actions}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {tokens.map((token) => {
              const status = tokenStatus(token);
              const target = targetLabel(token, libraries);
              return (
                <TableRow key={token.token}>
                  <TableCell>
                    <span className="block font-medium">{target}</span>
                    <span className="block text-xs text-on-surface-variant">
                      {token.scope_type === "library" ? strings.admin.shares.libraryScope : strings.admin.shares.itemScope}
                    </span>
                  </TableCell>
                  <TableCell>
                    <Badge variant={STATUS_VARIANT[status]}>{statusLabel(status)}</Badge>
                  </TableCell>
                  <TableCell className="text-on-surface-variant">
                    {token.expires_at != null ? formatDate(token.expires_at) : strings.admin.shares.never}
                  </TableCell>
                  <TableCell className="text-right">
                    <span className="inline-flex items-center gap-1.5">
                      {status !== "revoked" && (
                        <Button
                          variant="outline"
                          size="sm"
                          className="gap-1"
                          aria-label={strings.admin.shares.revokeLabel(target)}
                          onClick={() => setRevokeTarget(token)}
                        >
                          <Unlink className="h-3.5 w-3.5" aria-hidden="true" />
                          {strings.admin.shares.revoke}
                        </Button>
                      )}
                      <Button
                        variant="ghost"
                        size="sm"
                        className="gap-1 text-on-surface-variant hover:bg-surface-container hover:text-error"
                        aria-label={strings.admin.shares.deleteLabel(target)}
                        onClick={() => setDeleteTarget(token)}
                      >
                        <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
                        {strings.admin.shares.delete}
                      </Button>
                    </span>
                  </TableCell>
                </TableRow>
              );
            })}
          </TableBody>
        </Table>
      )}

      <CreateShareTokenDialog open={createOpen} onOpenChange={setCreateOpen} libraries={libraries} />

      <Dialog
        open={revokeTarget !== null}
        onOpenChange={(open) => {
          if (!open) setRevokeTarget(null);
        }}
        title={strings.admin.shares.revokeTitle}
        description={strings.admin.shares.revokeBody}
      >
        <div className="space-y-4">
          {mutationError && (
            <p role="alert" className="text-sm text-error">
              {strings.admin.users.errorSaving}
            </p>
          )}
          <div className="flex justify-end gap-3">
            <Button variant="ghost" onClick={() => setRevokeTarget(null)}>
              {strings.common.cancel}
            </Button>
            <Button variant="destructive" onClick={() => void confirmRevoke()} disabled={revoking}>
              {strings.admin.shares.revoke}
            </Button>
          </div>
        </div>
      </Dialog>

      <Dialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={strings.admin.shares.deleteTitle}
        description={strings.admin.shares.deleteBody}
      >
        <div className="space-y-4">
          {mutationError && (
            <p role="alert" className="text-sm text-error">
              {strings.admin.users.errorSaving}
            </p>
          )}
          <div className="flex justify-end gap-3">
            <Button variant="ghost" onClick={() => setDeleteTarget(null)}>
              {strings.common.cancel}
            </Button>
            <Button variant="destructive" onClick={() => void confirmDelete()} disabled={deleting}>
              {strings.admin.shares.delete}
            </Button>
          </div>
        </div>
      </Dialog>
    </AdminPageLayout>
  );
}
