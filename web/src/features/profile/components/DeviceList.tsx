import { useState } from "react";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Select } from "@/components/ui/Select";
import { strings } from "@/lib/strings";
import { formatRelativeTime, isActiveNow } from "@/lib/format";
import {
  useMergeDevice,
  useOwnDevices,
  useRenameDevice,
  useRevokeDevice,
} from "@/features/profile/hooks/use-devices";

/** The caller's own devices — one row per browser/app installation, with
 *  rename, sign-out, and merge-into-another-device. */
export function DeviceList() {
  const { data, isLoading, isError } = useOwnDevices();
  const revoke = useRevokeDevice();
  const rename = useRenameDevice();
  const merge = useMergeDevice();
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");

  if (isLoading) {
    return <p className="text-sm text-on-surface-variant">{strings.profile.loading}</p>;
  }
  if (isError || !data) {
    return <p className="text-sm text-error">{strings.profile.devices.error}</p>;
  }
  if (data.length === 0) {
    return <p className="text-sm text-on-surface-variant">{strings.profile.devices.empty}</p>;
  }

  return (
    <div className="space-y-2">
      {(revoke.isError || rename.isError || merge.isError) && (
        <p role="alert" className="text-sm text-error">
          {strings.profile.devices.error}
        </p>
      )}
      <ul className="space-y-2">
        {data.map((device) => {
          const title = device.name ?? device.label ?? device.kind;
          const others = data.filter((other) => other.id !== device.id);
          return (
            <li
              key={device.id}
              className="rounded-lg border border-outline-variant/40 px-3 py-3"
            >
              <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="min-w-0">
                  {editing === device.id ? (
                    <div className="flex items-center gap-2">
                      <Input
                        value={draft}
                        aria-label={strings.profile.devices.rename}
                        onChange={(event) => setDraft(event.target.value)}
                        className="h-8"
                      />
                      <Button
                        size="sm"
                        variant="accent"
                        disabled={rename.isPending}
                        onClick={() => {
                          rename.mutate({ id: device.id, name: draft.trim() || null });
                          setEditing(null);
                        }}
                      >
                        {strings.profile.devices.save}
                      </Button>
                    </div>
                  ) : (
                    <p className="text-sm text-on-surface">{title}</p>
                  )}
                  <p className="text-xs text-on-surface-variant">
                    {[device.platform, device.browser].filter(Boolean).join(" · ")}
                  </p>
                  <p className="text-xs text-on-surface-variant">
                    {strings.profile.devices.lastActive}{" "}
                    {isActiveNow(device.last_seen_at)
                      ? strings.common.activeNow
                      : formatRelativeTime(device.last_seen_at)}{" "}
                    · {strings.profile.devices.sessions(device.active_session_count)}
                  </p>
                </div>
                <div className="flex items-center gap-2">
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      setEditing(device.id);
                      setDraft(device.name ?? "");
                    }}
                  >
                    {strings.profile.devices.rename}
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    className="text-error"
                    disabled={revoke.isPending}
                    onClick={() => revoke.mutate(device.id)}
                  >
                    {revoke.isPending
                      ? strings.profile.devices.revoking
                      : strings.profile.devices.revoke}
                  </Button>
                </div>
              </div>
              {others.length > 0 && (
                <div className="mt-2 flex items-center gap-2">
                  <label
                    htmlFor={`merge-${device.id}`}
                    className="text-xs text-on-surface-variant"
                  >
                    {strings.profile.devices.mergeInto}
                  </label>
                  <Select
                    id={`merge-${device.id}`}
                    value=""
                    disabled={merge.isPending}
                    onChange={(event) => {
                      if (event.target.value) {
                        merge.mutate({ id: device.id, targetId: event.target.value });
                      }
                    }}
                    options={[
                      { value: "", label: strings.profile.devices.merge },
                      ...others.map((other) => ({
                        value: other.id,
                        label: other.name ?? other.label ?? other.kind,
                      })),
                    ]}
                    className="h-8"
                  />
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
