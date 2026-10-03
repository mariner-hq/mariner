import { Badge } from "@/components/ui/Badge";
import { strings } from "@/lib/strings";
import { useOwnSessions, useRevokeOwnSession } from "@/features/profile/hooks/use-profile";

function formatDate(seconds: number): string {
  return new Date(seconds * 1000).toLocaleDateString();
}

/** The caller's own sessions with per-device sign-out. */
export function SessionList() {
  const { data, isLoading, isError } = useOwnSessions();
  const revoke = useRevokeOwnSession();

  if (isLoading) {
    return <p className="text-sm text-on-surface-variant">{strings.profile.loading}</p>;
  }
  if (isError || !data) {
    return <p className="text-sm text-error">{strings.profile.sessions.error}</p>;
  }
  if (data.length === 0) {
    return <p className="text-sm text-on-surface-variant">{strings.profile.sessions.empty}</p>;
  }

  return (
    <div className="space-y-2">
      {revoke.isError && (
        <p role="alert" className="text-sm text-error">
          {strings.profile.sessions.error}
        </p>
      )}
      <ul className="space-y-2">
        {data.map((session) => (
          <li
            key={session.id}
            className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-outline-variant/40 px-3 py-2"
          >
            <div className="min-w-0">
              <p className="text-sm text-on-surface">
                {session.username}
                {session.is_current && (
                  <Badge variant="accent" className="ml-2">
                    {strings.profile.sessions.current}
                  </Badge>
                )}
              </p>
              <p className="text-xs text-on-surface-variant">
                {strings.profile.sessions.created} {formatDate(session.created_at)} ·{" "}
                {strings.profile.sessions.expires} {formatDate(session.expires_at)}
              </p>
            </div>
            <button
              type="button"
              onClick={() => revoke.mutate(session.id)}
              disabled={revoke.isPending}
              className="rounded-md px-2 py-1 text-xs text-error transition-colors hover:bg-error-container/40 disabled:opacity-50"
            >
              {revoke.isPending ? strings.profile.sessions.revoking : strings.profile.sessions.revoke}
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}
