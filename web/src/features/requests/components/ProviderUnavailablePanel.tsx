import { ManualRequestForm } from "@/features/requests/components/ManualRequestForm";
import { providerErrorCopy } from "@/features/requests/lib/request-utils";
import type { MediaRequest } from "@/features/requests/hooks/use-requests";
import { strings } from "@/lib/strings";

/** Provider-unavailable state: the warning plus the manual request form. */
export function ProviderUnavailablePanel({
  error,
  initialTitle,
  onCreated,
  onCancel,
}: {
  error: unknown;
  initialTitle: string;
  onCreated: (request: MediaRequest) => void;
  onCancel: () => void;
}) {
  return (
    <div className="space-y-4">
      <div role="alert" className="space-y-1 rounded-lg border border-warning/30 bg-warning/10 p-3">
        <p className="font-medium text-on-surface">
          {strings.requests.providerUnavailableTitle}
        </p>
        <p className="text-sm text-on-surface-variant">
          {strings.requests.providerUnavailableBody}
        </p>
        <p className="text-xs text-on-surface-variant">{providerErrorCopy(error)}</p>
      </div>
      <ManualRequestForm
        initialTitle={initialTitle}
        onCreated={onCreated}
        onCancel={onCancel}
      />
    </div>
  );
}
