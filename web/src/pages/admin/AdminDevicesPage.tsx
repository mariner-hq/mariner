import { useState } from "react";
import { Monitor, ShieldOff } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { useRevokeSession, useSessions } from "@/hooks/use-sessions";
import { isApiError } from "@/lib/api";
import { formatDate } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type SessionResponse = components["schemas"]["SessionResponse"];

/** Signed-in sessions grouped by user, with revoke (12 device management).
 *  Revoking the current session signs the admin out — the server rejects the
 *  session on the next request, so the page redirects to login. */
export function AdminDevicesPage() {
  const { data: sessions = [], isPending, isError, refetch } = useSessions();
  const revokeSession = useRevokeSession();
  const [revokeTarget, setRevokeTarget] = useState<SessionResponse | null>(null);
  const [revokeError, setRevokeError] = useState<string | null>(null);

  // Preserve server order; each user's sessions keep their relative order.
  const byUser = new Map<string, SessionResponse[]>();
  for (const session of sessions) {
    const group = byUser.get(session.username) ?? [];
    group.push(session);
    byUser.set(session.username, group);
  }

  const now = Math.floor(Date.now() / 1000);

  return (
    <AdminPageLayout title={strings.admin.devices.title} body={strings.settings.devicesBody}>
      {isPending ? (
        <LoadingState label={strings.common.loading} />
      ) : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : byUser.size === 0 ? (
        <EmptyState className="min-h-0" title={strings.admin.devices.empty} />
      ) : (
        <div className="space-y-6">
          {Array.from(byUser.entries()).map(([username, userSessions]) => (
            <section key={username} aria-label={username}>
              <h2 className="mb-2 text-headline-md font-headline-md text-on-surface">
                {userSessions[0].display_name ?? username}
              </h2>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>{strings.admin.devices.device}</TableHead>
                    <TableHead>{strings.admin.devices.signedIn}</TableHead>
                    <TableHead>{strings.admin.devices.expires}</TableHead>
                    <TableHead className="text-right">{strings.admin.devices.revoke}</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {userSessions.map((session) => {
                    const expired = session.expires_at <= now;
                    return (
                      <TableRow key={session.id}>
                        <TableCell>
                          <span className="flex items-center gap-2">
                            <Monitor className="h-4 w-4 text-on-surface-variant" aria-hidden="true" />
                            <span className="flex items-center gap-2">
                              <span className="font-medium">{session.username}</span>
                              {session.is_current && <Badge variant="accent">{strings.admin.devices.thisDevice}</Badge>}
                              {expired && <Badge variant="muted">{strings.admin.devices.expired}</Badge>}
                            </span>
                          </span>
                        </TableCell>
                        <TableCell className="text-on-surface-variant">{formatDate(session.created_at)}</TableCell>
                        <TableCell className="text-on-surface-variant">{formatDate(session.expires_at)}</TableCell>
                        <TableCell className="text-right">
                          <Button variant="ghost" size="sm" className="gap-1.5" onClick={() => setRevokeTarget(session)}>
                            <ShieldOff className="h-4 w-4" aria-hidden="true" />
                            {strings.admin.devices.revoke}
                          </Button>
                        </TableCell>
                      </TableRow>
                    );
                  })}
                </TableBody>
              </Table>
            </section>
          ))}
        </div>
      )}

      <Dialog
        open={revokeTarget !== null}
        onOpenChange={(open) => {
          if (!open) setRevokeTarget(null);
        }}
        title={strings.admin.devices.revokeTitle}
        description={strings.admin.devices.revokeBody}
      >
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={() => setRevokeTarget(null)}>
            {strings.common.cancel}
          </Button>
          <Button
            variant="destructive"
            disabled={revokeSession.isPending}
            onClick={() => {
              if (!revokeTarget) return;
              const current = revokeTarget;
              setRevokeError(null);
              revokeSession.mutate(current.id, {
                onSuccess: () => {
                  setRevokeTarget(null);
                  if (current.is_current) {
                    // The revoked session was the admin's own — the server
                    // rejects it on the next request, so send them to login.
                    window.location.href = "/login";
                  }
                },
                onError: (err) =>
                  setRevokeError(isApiError(err) ? err.message : strings.common.unknownError),
              });
            }}
          >
            {strings.admin.devices.revoke}
          </Button>
        </div>
        {revokeError && (
          <p role="alert" className="text-sm text-error">
            {revokeError}
          </p>
        )}
      </Dialog>
    </AdminPageLayout>
  );
}
