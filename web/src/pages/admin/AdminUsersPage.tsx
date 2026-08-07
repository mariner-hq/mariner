import { useEffect, useState } from "react";
import { Link } from "@tanstack/react-router";
import { Pencil, Trash2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Avatar } from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { components } from "@/types/api";
import { useAdminUsers } from "@/hooks/use-admin-users";
import { strings } from "@/lib/strings";

type UserResponse = components["schemas"]["UserResponse"];

/** Admin user list — roles, limits, edit/delete (10 users list). */
export function AdminUsersPage() {
  const { data = [] } = useAdminUsers();
  // Editable-draft copy of the (mock) server rows: local add/delete edits
  // live here until the API swap routes them through the cache (ADR-038).
  const [users, setUsers] = useState<UserResponse[]>(data);
  const [addOpen, setAddOpen] = useState(false);
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [isAdmin, setIsAdmin] = useState(false);

  // Fresh form whenever the dialog opens — a dismissed draft must not stick.
  useEffect(() => {
    if (addOpen) {
      setUsername("");
      setDisplayName("");
      setIsAdmin(false);
    }
  }, [addOpen]);

  function addUser() {
    if (!username.trim()) return;
    const user: UserResponse = {
      id: `u-${Date.now()}`,
      username: username.trim(),
      display_name: displayName.trim() || null,
      is_admin: isAdmin,
      created_at: Math.floor(Date.now() / 1000),
      updated_at: Math.floor(Date.now() / 1000),
    };
    setUsers((current) => [...current, user]);
    setUsername("");
    setDisplayName("");
    setIsAdmin(false);
    setAddOpen(false);
  }

  return (
    <AdminPageLayout
      title={strings.admin.nav.users}
      body={strings.admin.users.body}
      actions={
        <Button variant="accent" onClick={() => setAddOpen(true)}>
          {strings.admin.users.addUser}
        </Button>
      }
    >
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>{strings.admin.users.username}</TableHead>
            <TableHead>{strings.admin.users.role}</TableHead>
            <TableHead>{strings.admin.users.contentLimit}</TableHead>
            <TableHead className="text-right">{strings.admin.users.edit}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {users.map((user) => (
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
              <TableCell className="text-right">
                <span className="inline-flex items-center gap-2">
                  <Link
                    to="/admin/users/$id"
                    params={{ id: user.id }}
                    aria-label={`${strings.admin.users.edit} ${user.username}`}
                    className="rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
                  >
                    <Pencil className="h-4 w-4" />
                  </Link>
                  <button
                    type="button"
                    aria-label={`${strings.admin.users.delete} ${user.username}`}
                    onClick={() => setUsers((current) => current.filter((entry) => entry.id !== user.id))}
                    className="rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-error"
                  >
                    <Trash2 className="h-4 w-4" />
                  </button>
                </span>
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>

      <Dialog open={addOpen} onOpenChange={setAddOpen} title={strings.admin.users.newUserTitle}>
        <form
          className="space-y-4"
          onSubmit={(event) => {
            event.preventDefault();
            addUser();
          }}
        >
          <div className="space-y-2">
            <Label htmlFor="new-username">{strings.auth.username}</Label>
            <Input id="new-username" value={username} onChange={(event) => setUsername(event.target.value)} required />
          </div>
          <div className="space-y-2">
            <Label htmlFor="new-display">{strings.admin.users.displayName}</Label>
            <Input id="new-display" value={displayName} onChange={(event) => setDisplayName(event.target.value)} />
          </div>
          <div className="flex items-center justify-between">
            <span className="text-sm font-medium text-on-surface">{strings.admin.users.isAdmin}</span>
            <Switch checked={isAdmin} onCheckedChange={setIsAdmin} label={strings.admin.users.isAdmin} />
          </div>
          <Button type="submit" variant="accent" className="w-full" disabled={!username.trim()}>
            {strings.admin.users.create}
          </Button>
        </form>
      </Dialog>
    </AdminPageLayout>
  );
}
