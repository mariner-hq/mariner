import { useState } from "react";
import { Check, Link2, Share2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { useCreateShareToken } from "@/hooks/use-share-tokens";
import { strings } from "@/lib/strings";
import { ShareQr } from "@/pages/admin/shares/ShareQr";
import { shareLink, type ShareTokenResponse } from "@/pages/admin/shares/share-token-utils";

/** One-button server invite: mints a 7-day server-wide token and shows its link + QR. */
const INVITE_EXPIRY_SECONDS = 7 * 24 * 3600;

export function ShareServerButton() {
  const createToken = useCreateShareToken();
  const [created, setCreated] = useState<ShareTokenResponse | null>(null);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState(false);

  async function invite() {
    setError(false);
    try {
      const token = await createToken.mutateAsync({
        scope_type: "server",
        expires_in_seconds: INVITE_EXPIRY_SECONDS,
      });
      if (!token.token) {
        setError(true);
        return;
      }
      setCreated(token);
      setCopied(false);
    } catch {
      setError(true);
    }
  }

  async function copy() {
    if (!created?.token) return;
    try {
      await navigator.clipboard.writeText(shareLink(created.token));
      setCopied(true);
    } catch {
      // The link stays visible for manual copying.
    }
  }

  return (
    <div className="flex flex-col items-end gap-1">
      <Button
        variant="outline"
        className="gap-2"
        onClick={() => void invite()}
        disabled={createToken.isPending}
      >
        <Share2 className="h-4 w-4" aria-hidden="true" />
        {strings.admin.shares.invite}
      </Button>
      {error && (
        <p role="alert" className="text-sm text-error">
          {strings.admin.shares.inviteError}
        </p>
      )}

      <Dialog
        open={created !== null}
        onOpenChange={(next) => {
          if (!next) {
            setCreated(null);
            setCopied(false);
          }
        }}
        title={strings.admin.shares.invite}
      >
        {created?.token && (
          <div className="space-y-4 text-center">
            <p className="text-sm text-on-surface-variant">{strings.admin.shares.inviteHint}</p>
            <div className="flex justify-center">
              <ShareQr value={shareLink(created.token)} />
            </div>
            <code className="block break-all rounded-lg border border-outline-variant/40 bg-surface-container p-3 text-xs text-on-surface">
              {shareLink(created.token)}
            </code>
            <Button variant="accent" className="w-full gap-2" onClick={() => void copy()}>
              {copied ? (
                <Check className="h-4 w-4" aria-hidden="true" />
              ) : (
                <Link2 className="h-4 w-4" aria-hidden="true" />
              )}
              {copied ? strings.admin.shares.copied : strings.admin.shares.copyLink}
            </Button>
          </div>
        )}
      </Dialog>
    </div>
  );
}
