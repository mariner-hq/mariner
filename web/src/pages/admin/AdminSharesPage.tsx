import { useState } from "react";
import { Plus, Trash2, Unlink } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { useLibraries } from "@/hooks/use-libraries";
import {
  useDeleteShareToken,
  useRevokeShareToken,
  useShareTokens,
} from "@/hooks/use-share-tokens";
import { formatDate } from "@/lib/format";
import { strings } from "@/lib/strings";
import { CreateShareTokenDialog } from "@/pages/admin/shares/CreateShareTokenDialog";
import { ShareServerButton } from "@/pages/admin/shares/ShareServerButton";
import {
  STATUS_VARIANT,
  scopeLabel,
  statusLabel,
  targetLabel,
  tokenStatus,
  type ShareTokenResponse,
} from "@/pages/admin/shares/share-token-utils";

/** Share-token management — list, create, revoke, delete. */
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
        <div className="flex items-start gap-3">
          <ShareServerButton />
          <Button variant="accent" onClick={() => setCreateOpen(true)} className="gap-2">
            <Plus className="h-4 w-4" aria-hidden="true" />
            {strings.admin.shares.create}
          </Button>
        </div>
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
                      {scopeLabel(token.scope_type)}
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

      <ConfirmDialog
        open={revokeTarget !== null}
        onOpenChange={(open) => {
          if (!open) setRevokeTarget(null);
        }}
        title={strings.admin.shares.revokeTitle}
        description={strings.admin.shares.revokeBody}
        confirmLabel={strings.admin.shares.revoke}
        busyLabel={strings.admin.shares.revoke}
        busy={revoking}
        error={mutationError}
        errorMessage={strings.admin.users.errorSaving}
        onConfirm={() => void confirmRevoke()}
      />

      <ConfirmDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={strings.admin.shares.deleteTitle}
        description={strings.admin.shares.deleteBody}
        confirmLabel={strings.admin.shares.delete}
        busyLabel={strings.admin.shares.delete}
        busy={deleting}
        error={mutationError}
        errorMessage={strings.admin.users.errorSaving}
        onConfirm={() => void confirmDelete()}
      />
    </AdminPageLayout>
  );
}
