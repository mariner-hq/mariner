import { useState } from "react";
import { Link } from "@tanstack/react-router";
import { Pencil, Trash2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Avatar } from "@/components/ui/Avatar";
import { Badge } from "@/components/ui/Badge";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Button } from "@/components/ui/Button";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { useAdminUsers, useDeleteUser, useLastActiveByUser } from "@/hooks/use-admin-users";
import { useCurrentUser } from "@/hooks/use-auth";
import { avatarUrl } from "@/features/profile/lib/avatar-art";
import { formatDate, formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import { AddUserDialog } from "@/pages/admin/users/AddUserDialog";
import type { components } from "@/types/api";

type UserResponse = components["schemas"]["UserResponse"];

function kindLabel(kind: string): string {
  const labels: Record<string, string> = {
    standard: strings.profile.kinds.standard,
    kid: strings.profile.kinds.kid,
    grandparent: strings.profile.kinds.grandparent,
  };
  return labels[kind] ?? kind;
}

/** Admin user list — roles, content limits, edit/delete (MAR-033). */
export function AdminUsersPage() {
  const { data: users = [], isPending, isError, refetch } = useAdminUsers();
  const { data: currentUser } = useCurrentUser();
  const lastActiveByUser = useLastActiveByUser();
  const deleteUser = useDeleteUser();
  const [addOpen, setAddOpen] = useState(false);
  const [addFormKey, setAddFormKey] = useState(0);
  const [deleteTarget, setDeleteTarget] = useState<UserResponse | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState(false);

  // Fresh form whenever the Add button is clicked — a dismissed draft must
  // not stick. The reset is user intent, so it lives in the click handler, not
  // an [open]-driven effect (ADR-043); a key bump remounts the dialog's form
  // state with the same effect.
  function openAddDialog() {
    setAddFormKey((key) => key + 1);
    setAddOpen(true);
  }

  async function confirmDelete() {
    if (!deleteTarget) return;
    setDeleting(true);
    setDeleteError(false);
    try {
      await deleteUser.mutateAsync(deleteTarget.id);
      setDeleteTarget(null);
    } catch {
      setDeleteError(true);
    } finally {
      setDeleting(false);
    }
  }

  return (
    <AdminPageLayout
      title={strings.admin.nav.users}
      body={strings.admin.users.body}
      actions={
        <Button variant="accent" onClick={openAddDialog}>
          {strings.admin.users.addUser}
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
      ) : users.length === 0 ? (
        <EmptyState
          title={strings.admin.users.emptyTitle}
          body={strings.admin.users.emptyBody}
          action={
            <Button variant="accent" onClick={openAddDialog}>
              {strings.admin.users.emptyAction}
            </Button>
          }
        />
      ) : (
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>{strings.admin.users.username}</TableHead>
              <TableHead>{strings.admin.users.role}</TableHead>
              <TableHead>{strings.admin.users.contentLimit}</TableHead>
              <TableHead>{strings.admin.users.lastActive}</TableHead>
              <TableHead>{strings.admin.users.created}</TableHead>
              <TableHead className="text-right">{strings.admin.users.edit}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {users.map((user) => {
              // Delete-self guard: an admin must never remove the account they
              // are signed in as (the last admin lockout would strand the server).
              const isSelf = user.id === currentUser?.id;
              const lastActive = lastActiveByUser.get(user.id);
              return (
                <TableRow key={user.id}>
                  <TableCell>
                    <span className="flex items-center gap-3">
                      <Avatar
                        name={user.display_name ?? user.username}
                        src={avatarUrl(user.profile.avatar_key)}
                        size="md"
                      />
                      <span>
                        <span className="block font-medium">{user.display_name ?? user.username}</span>
                        <span className="block text-xs text-on-surface-variant">{strings.shell.atUsername(user.username)}</span>
                      </span>
                    </span>
                  </TableCell>
                  <TableCell>
                    <span className="flex flex-wrap gap-1">
                      <Badge variant={user.is_admin ? "accent" : "muted"}>
                        {user.is_admin ? strings.admin.users.admin : strings.admin.users.standard}
                      </Badge>
                      {user.profile.kind !== "standard" && (
                        <Badge variant="outline">{kindLabel(user.profile.kind)}</Badge>
                      )}
                    </span>
                  </TableCell>
                  <TableCell className="text-on-surface-variant">
                    {user.profile.max_content_rating ?? strings.admin.users.unrestricted}
                  </TableCell>
                  <TableCell className="text-on-surface-variant">
                    {lastActive !== undefined ? formatRelativeTime(lastActive) : strings.admin.users.neverActive}
                  </TableCell>
                  <TableCell className="text-on-surface-variant">{formatDate(user.created_at)}</TableCell>
                  <TableCell className="text-right">
                    <span className="inline-flex items-center gap-2">
                      <Link
                        to="/admin/users/$id"
                        params={{ id: user.id }}
                        aria-label={strings.admin.users.editLabel(user.username)}
                        className="rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
                      >
                        <Pencil className="h-4 w-4" />
                      </Link>
                      <button
                        type="button"
                        aria-label={strings.admin.users.deleteLabel(user.username)}
                        disabled={isSelf}
                        onClick={() => setDeleteTarget(user)}
                        className="rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-error disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:bg-transparent disabled:hover:text-on-surface-variant"
                      >
                        <Trash2 className="h-4 w-4" />
                      </button>
                    </span>
                  </TableCell>
                </TableRow>
              );
            })}
          </TableBody>
        </Table>
      )}

      <AddUserDialog key={addFormKey} open={addOpen} onOpenChange={setAddOpen} />

      <ConfirmDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={strings.admin.users.deleteUserTitle}
        description={strings.admin.users.deleteUserBody}
        confirmLabel={strings.admin.users.delete}
        busyLabel={strings.admin.users.deleting}
        busy={deleting}
        error={deleteError}
        errorMessage={strings.admin.users.errorSaving}
        onConfirm={() => void confirmDelete()}
      />
    </AdminPageLayout>
  );
}
