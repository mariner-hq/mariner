import { useEffect, useId, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { useChangePassword } from "@/features/profile/hooks/use-profile";

export interface ChangePasswordDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

/** Self-service password change. The current password is required and the
 *  change revokes the account's other sessions (keeping this one). */
export function ChangePasswordDialog({ open, onOpenChange }: ChangePasswordDialogProps) {
  const change = useChangePassword();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [done, setDone] = useState(false);
  const currentId = useId();
  const nextId = useId();

  useEffect(() => {
    if (!open) {
      setCurrent("");
      setNext("");
      setDone(false);
    }
  }, [open]);

  function submit(event: FormEvent) {
    event.preventDefault();
    setDone(false);
    change.mutate(
      { current_password: current, new_password: next },
      {
        onSuccess: () => {
          setDone(true);
          setCurrent("");
          setNext("");
        },
      },
    );
  }

  const error = change.error;
  const errorMessage = error
    ? isApiError(error) && error.code === "unprocessable_entity"
      ? strings.profile.password.tooShort
      : isApiError(error) && error.code === "unauthorized"
        ? strings.profile.password.wrongCurrent
        : strings.profile.password.error
    : null;

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={strings.profile.password.title}>
      <form onSubmit={submit} className="space-y-4">
        <div className="space-y-1.5">
          <Label htmlFor={currentId}>{strings.profile.password.current}</Label>
          <Input
            id={currentId}
            type="password"
            autoComplete="current-password"
            value={current}
            onChange={(event) => setCurrent(event.target.value)}
            required
          />
        </div>
        <div className="space-y-1.5">
          <Label htmlFor={nextId}>{strings.profile.password.next}</Label>
          <Input
            id={nextId}
            type="password"
            autoComplete="new-password"
            value={next}
            onChange={(event) => setNext(event.target.value)}
            required
          />
        </div>
        {errorMessage && (
          <p role="alert" className="text-sm text-error">
            {errorMessage}
          </p>
        )}
        {done && (
          <p role="status" className="text-sm text-accent-sea-glass">
            {strings.profile.password.changed}
          </p>
        )}
        <div className="flex justify-end">
          <Button type="submit" variant="accent" disabled={change.isPending}>
            {change.isPending ? strings.profile.password.submitting : strings.profile.password.submit}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
