import { useState } from "react";
import { Link } from "@tanstack/react-router";
import { Pencil, Trash2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Avatar } from "@/components/ui/Avatar";
import { Badge } from "@/components/ui/Badge";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Switch } from "@/components/ui/Switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { useAdminUsers, useCreateUser, useDeleteUser } from "@/hooks/use-admin-users";
import { useCurrentUser } from "@/hooks/use-auth";
import { useSessions } from "@/hooks/use-sessions";
import { isApiError } from "@/lib/api";
import { formatDate, formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type UserResponse = components["schemas"]["UserResponse"];

/** Most recent session start per user — the "Last active" column's source.
 *  A user with no sessions (or only expired ones) shows the fallback below. */
function useLastActiveByUser() {
  const { data: sessions } = useSessions();
  const lastActive = new Map<string, number>();
  for (const session of sessions ?? []) {
    const previous = lastActive.get(session.user_id);
    if (previous === undefined || session.created_at > previous) {
      lastActive.set(session.user_id, session.created_at);
    }
  }
  return lastActive;
}

/** Admin user list — roles, content limits, edit/delete (MAR-033). */
export function AdminUsersPage() {
  const { data: users = [], isPending, isError, refetch } = useAdminUsers();
  const { data: currentUser } = useCurrentUser();
  const lastActiveByUser = useLastActiveByUser();
  const createUser = useCreateUser();
  const deleteUser = useDeleteUser();
  const [addOpen, setAddOpen] = useState(false);
  const [deleteTarget, setDeleteTarget] = useState<UserResponse | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [deleteError, setDeleteError] = useState(false);

  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [isAdmin, setIsAdmin] = useState(false);

  // Fresh form whenever the Add button is clicked — a dismissed draft must
  // not stick. The reset lives in the click handler, not an [open]-driven
  // effect (ADR-043: user intent belongs in event handlers).
  function openAddDialog() {
    setUsername("");
    setPassword("");
    setDisplayName("");
    setIsAdmin(false);
    setAddOpen(true);
  }

  async function addUser() {
    try {
      await createUser.mutateAsync({
        username: username.trim(),
        password,
        display_name: displayName.trim() || null,
        is_admin: isAdmin,
      });
      setAddOpen(false);
    } catch {
      // Inline error below the form; the dialog stays open so the draft survives.
    }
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
                      <Avatar name={user.display_name ?? user.username} size="md" />
                      <span>
                        <span className="block font-medium">{user.display_name ?? user.username}</span>
                        <span className="block text-xs text-on-surface-variant">{strings.shell.atUsername(user.username)}</span>
                      </span>
                    </span>
                  </TableCell>
                  <TableCell>
                    <Badge variant={user.is_admin ? "accent" : "muted"}>
                      {user.is_admin ? strings.admin.users.admin : strings.admin.users.standard}
                    </Badge>
                  </TableCell>
                  <TableCell className="text-on-surface-variant">
                    {user.max_content_rating ?? strings.admin.users.unrestricted}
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

      <Dialog
        open={addOpen}
        onOpenChange={setAddOpen}
        title={strings.admin.users.newUserTitle}
      >
        <form
          className="space-y-4"
          onSubmit={(event) => {
            event.preventDefault();
            void addUser();
          }}
        >
          <div className="space-y-2">
            <Label htmlFor="new-username">{strings.auth.username}</Label>
            <Input id="new-username" value={username} onChange={(event) => setUsername(event.target.value)} required />
          </div>
          <div className="space-y-2">
            <Label htmlFor="new-password">{strings.admin.users.password}</Label>
            <Input
              id="new-password"
              type="password"
              value={password}
              onChange={(event) => setPassword(event.target.value)}
              minLength={8}
              required
            />
          </div>
          <div className="space-y-2">
            <Label htmlFor="new-display">{strings.admin.users.displayName}</Label>
            <Input id="new-display" value={displayName} onChange={(event) => setDisplayName(event.target.value)} />
          </div>
          <div className="flex items-center justify-between">
            <span className="text-sm font-medium text-on-surface">{strings.admin.users.isAdmin}</span>
            <Switch checked={isAdmin} onCheckedChange={setIsAdmin} label={strings.admin.users.isAdmin} />
          </div>
          {createUser.isError && (
            <p role="alert" className="text-sm text-error">
              {isApiError(createUser.error)
                ? createUser.error.message
                : strings.admin.users.errorSaving}
            </p>
          )}
          <Button
            type="submit"
            variant="accent"
            className="w-full"
            disabled={!username.trim() || password.length < 8 || createUser.isPending}
          >
            {createUser.isPending ? strings.admin.users.creating : strings.admin.users.create}
          </Button>
        </form>
      </Dialog>

      <Dialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={strings.admin.users.deleteUserTitle}
        description={strings.admin.users.deleteUserBody}
      >
        <div className="space-y-4">
          {deleteError && (
            <p role="alert" className="text-sm text-error">
              {strings.admin.users.errorSaving}
            </p>
          )}
          <div className="flex justify-end gap-3">
            <Button variant="ghost" onClick={() => setDeleteTarget(null)}>
              {strings.common.cancel}
            </Button>
            <Button variant="destructive" onClick={() => void confirmDelete()} disabled={deleting}>
              {deleting ? strings.admin.users.deleting : strings.admin.users.delete}
            </Button>
          </div>
        </div>
      </Dialog>
    </AdminPageLayout>
  );
}
