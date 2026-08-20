import { useState } from "react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Switch } from "@/components/ui/Switch";
import { useCreateUser } from "@/hooks/use-admin-users";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";

/** Create-user dialog (MAR-033): username, password, display name, role.
 *  The form state is fresh on every open — a dismissed draft must not stick
 *  (the page resets it in the open handler). */
export function AddUserDialog({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const createUser = useCreateUser();
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [isAdmin, setIsAdmin] = useState(false);

  async function addUser() {
    try {
      await createUser.mutateAsync({
        username: username.trim(),
        password,
        display_name: displayName.trim() || null,
        is_admin: isAdmin,
      });
      onOpenChange(false);
    } catch {
      // Inline error below the form; the dialog stays open so the draft survives.
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={strings.admin.users.newUserTitle}>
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
            {isApiError(createUser.error) ? createUser.error.message : strings.admin.users.errorSaving}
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
  );
}
