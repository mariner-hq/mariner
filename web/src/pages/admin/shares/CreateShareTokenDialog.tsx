import { useEffect, useState } from "react";
import { Check, Link2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Select } from "@/components/ui/Select";
import { useCreateShareToken, useLibraryShareItems } from "@/hooks/use-share-tokens";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import {
  EXPIRY_OPTIONS,
  SCOPE_OPTIONS,
  isScope,
  shareLink,
  type ExpiryValue,
  type LibraryResponse,
  type ScopeType,
  type ShareTokenResponse,
} from "@/pages/admin/shares/share-token-utils";
import { ShareQr } from "@/pages/admin/shares/ShareQr";

/** Create-share dialog: scope (library/item) + target pickers backed by real
 *  data + expiry chips; posts to `POST /api/v1/share-tokens` and shows the link. */
export function CreateShareTokenDialog({
  open,
  onOpenChange,
  libraries,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  libraries: LibraryResponse[];
}) {
  const createToken = useCreateShareToken();
  const [scopeType, setScopeType] = useState<ScopeType>("library");
  const [libraryId, setLibraryId] = useState("");
  const [itemId, setItemId] = useState("");
  const [expiry, setExpiry] = useState<ExpiryValue>("never");
  const [created, setCreated] = useState<ShareTokenResponse | null>(null);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState(false);

  const { data: items = [], isPending: itemsPending } = useLibraryShareItems(scopeType === "item" ? libraryId : "");

  // Preselect the first library once the list arrives (nothing selected yet).
  useEffect(() => {
    if (!libraryId && libraries.length > 0) setLibraryId(libraries[0].id);
  }, [libraries, libraryId]);

  function reset() {
    setScopeType("library");
    setLibraryId("");
    setItemId("");
    setExpiry("never");
    setCreated(null);
    setCopied(false);
    setError(false);
  }

  const scopeId = scopeType === "library" ? libraryId : itemId;
  const isServer = scopeType === "server";
  const canCreate = (isServer || scopeId.length > 0) && !createToken.isPending;

  async function submit() {
    setError(false);
    try {
      const seconds = EXPIRY_OPTIONS.find((option) => option.value === expiry)?.seconds ?? null;
      const token = await createToken.mutateAsync(
        isServer
          ? { scope_type: scopeType, expires_in_seconds: seconds }
          : { scope_type: scopeType, scope_id: scopeId, expires_in_seconds: seconds },
      );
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

  async function copyCreated() {
    if (!created?.token) return;
    try {
      await navigator.clipboard.writeText(shareLink(created.token));
      setCopied(true);
    } catch {
      // The link stays visible for manual copying when the clipboard is
      // unavailable or the write is rejected.
    }
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        onOpenChange(next);
        // Fresh form on every open — the created-link screen must not stick.
        if (!next) reset();
      }}
      title={strings.admin.shares.create}
    >
      {created?.token ? (
        <div className="space-y-4">
          <p className="flex items-center gap-2 text-sm text-accent-sea-glass">
            <Check className="h-4 w-4" aria-hidden="true" />
            {strings.admin.shares.createdLink}
          </p>
          <div className="flex justify-center">
            <ShareQr value={shareLink(created.token)} />
          </div>
          <code className="block break-all rounded-lg border border-outline-variant/40 bg-surface-container p-3 text-xs text-on-surface">
            {shareLink(created.token)}
          </code>
          <Button variant="accent" className="w-full gap-2" onClick={() => void copyCreated()}>
            <Link2 className="h-4 w-4" aria-hidden="true" />
            {copied ? strings.admin.shares.copied : strings.admin.shares.copyLink}
          </Button>
        </div>
      ) : (
        <div className="space-y-4">
          <div>
            <span className="text-sm font-medium text-on-surface">{strings.admin.shares.scope}</span>
            <Select
              aria-label={strings.admin.shares.scope}
              value={scopeType}
              onChange={(event) => {
                const value = event.target.value;
                if (isScope(value)) {
                  setScopeType(value);
                  setItemId("");
                }
              }}
              options={SCOPE_OPTIONS}
              className="mt-2 w-full"
            />
          </div>
          {!isServer && (
            <>
              <div>
                <span className="text-sm font-medium text-on-surface">{strings.admin.shares.library}</span>
                <Select
                  aria-label={strings.admin.shares.library}
                  value={libraryId}
                  onChange={(event) => {
                    setLibraryId(event.target.value);
                    setItemId("");
                  }}
                  options={libraries.map((lib) => ({ value: lib.id, label: lib.name }))}
                  disabled={libraries.length === 0}
                  className="mt-2 w-full"
                />
              </div>
              {scopeType === "item" && (
                <div>
                  <span className="text-sm font-medium text-on-surface">{strings.admin.shares.item}</span>
                  <Select
                    aria-label={strings.admin.shares.item}
                    value={itemId}
                    onChange={(event) => setItemId(event.target.value)}
                    options={items.map((item) => ({ value: item.id, label: item.title ?? item.id }))}
                    placeholder={itemsPending ? strings.common.loading : strings.admin.shares.item}
                    disabled={itemsPending || items.length === 0}
                    className="mt-2 w-full"
                  />
                </div>
              )}
            </>
          )}
          <div>
            <span className="text-sm font-medium text-on-surface">{strings.admin.shares.expiresIn}</span>
            <div className="mt-2 flex gap-2">
              {EXPIRY_OPTIONS.map((option) => {
                const active = expiry === option.value;
                return (
                  <button
                    key={option.value}
                    type="button"
                    onClick={() => setExpiry(option.value)}
                    className={cn(
                      "flex-1 rounded-md border px-3 py-2 text-sm transition-colors",
                      active
                        ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                        : "border-outline-variant text-on-surface-variant hover:text-on-surface",
                    )}
                  >
                    {option.label}
                  </button>
                );
              })}
            </div>
          </div>
          {error && (
            <p role="alert" className="text-sm text-error">
              {strings.admin.users.errorSaving}
            </p>
          )}
          <Button variant="accent" className="w-full" onClick={() => void submit()} disabled={!canCreate}>
            {strings.admin.shares.create}
          </Button>
        </div>
      )}
    </Dialog>
  );
}
