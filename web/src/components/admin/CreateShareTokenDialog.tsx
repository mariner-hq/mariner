import { useState } from "react";
import { Check, Link2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Select } from "@/components/ui/Select";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { MockShareToken } from "@/hooks/use-admin-settings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];
type ItemResponse = components["schemas"]["ItemResponse"];

const SCOPE_OPTIONS = [
  { value: "library", label: strings.guest.shareLibrary },
  { value: "item", label: strings.guest.shareOneTitle },
] as const;

type ScopeType = (typeof SCOPE_OPTIONS)[number]["value"];

/** Narrow a raw select value to the scope union (ADR-057: validated, not cast). */
function isScope(value: string): value is ScopeType {
  return SCOPE_OPTIONS.some((option) => option.value === value);
}

export function CreateShareTokenDialog({
  open,
  onOpenChange,
  libraries,
  items,
  onCreate,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  libraries: LibraryResponse[];
  items: ItemResponse[];
  onCreate: (token: MockShareToken) => void;
}) {
  const [scopeType, setScopeType] = useState<ScopeType>("library");
  // Separate ids per scope — one state feeding both selects would leave a
  // stale library id when switching to item scope.
  const [libraryId, setLibraryId] = useState(() => libraries[0]?.id ?? "");
  const [itemId, setItemId] = useState("");
  const [expiry, setExpiry] = useState("never");
  const [createdLink, setCreatedLink] = useState<string | null>(null);

  function createToken() {
    const target =
      scopeType === "library"
        ? libraries.find((lib) => lib.id === libraryId)?.name ?? libraryId
        : items.find((item) => item.id === itemId)?.title ?? itemId;
    const expiresAt = expiry === "never" ? null : Math.floor(Date.now() / 1000) + Number(expiry) * 3600;
    const token: MockShareToken = {
      id: `tok-${Date.now()}`,
      target,
      scopeType,
      status: "active",
      expiresAt,
    };
    onCreate(token);
    setCreatedLink(`https://media.example.com/share/${token.id}`);
  }

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        onOpenChange(next);
        // Fresh form on every open — the created-link screen must not stick.
        if (!next) setCreatedLink(null);
      }}
      title={strings.guest.shareTitle}
    >
      {createdLink ? (
        <div className="space-y-4">
          <p className="flex items-center gap-2 text-sm text-accent-sea-glass">
            <Check className="h-4 w-4" aria-hidden="true" />
            {strings.guest.created}
          </p>
          <code className="block break-all rounded-lg border border-outline-variant/40 bg-surface-container p-3 text-xs text-on-surface">{createdLink}</code>
          <Button variant="accent" className="w-full gap-2" onClick={() => setCreatedLink(null)}>
            <Link2 className="h-4 w-4" aria-hidden="true" />
            {strings.guest.copy}
          </Button>
        </div>
      ) : (
        <div className="space-y-4">
          <div>
            <span className="text-sm font-medium text-on-surface">{strings.guest.shareLibrary}</span>
            <Select
              aria-label={strings.guest.shareLibrary}
              value={libraryId}
              onChange={(event) => setLibraryId(event.target.value)}
              options={libraries.map((lib) => ({ value: lib.id, label: `${lib.name} (${strings.admin.itemsCount(lib.item_count)})` }))}
              className="mt-2 w-full"
            />
          </div>
          <div className="flex items-center gap-3">
            <span className="text-sm font-medium text-on-surface">{strings.guest.shareOneTitle}</span>
            <Select
              aria-label={strings.guest.shareOneTitle}
              value={scopeType}
              onChange={(event) => {
                const value = event.target.value;
                if (isScope(value)) setScopeType(value);
              }}
              options={SCOPE_OPTIONS}
            />
          </div>
          {scopeType === "item" && (
            <Select
              aria-label={strings.guest.shareOneTitle}
              value={itemId}
              onChange={(event) => setItemId(event.target.value)}
              options={items.slice(0, 6).map((item) => ({ value: item.id, label: item.title ?? item.id }))}
              className="w-full"
            />
          )}
          <div>
            <span className="text-sm font-medium text-on-surface">{strings.guest.linkExpiry}</span>
            <div className="mt-2 flex gap-2">
              {(["24", "720", "never"] as const).map((value) => {
                const active = expiry === value;
                const label = value === "24" ? strings.admin.shares.expiryHours(24) : value === "720" ? strings.admin.shares.expiryDays(30) : strings.guest.never;
                return (
                  <button
                    key={value}
                    type="button"
                    onClick={() => setExpiry(value)}
                    className={cn(
                      "flex-1 rounded-md border px-3 py-2 text-sm transition-colors",
                      active ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass" : "border-outline-variant text-on-surface-variant hover:text-on-surface",
                    )}
                  >
                    {label}
                  </button>
                );
              })}
            </div>
          </div>
          <Button variant="accent" className="w-full" onClick={createToken}>
            {strings.guest.create}
          </Button>
        </div>
      )}
    </Dialog>
  );
}
