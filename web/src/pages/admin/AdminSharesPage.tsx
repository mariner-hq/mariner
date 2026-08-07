import { useState } from "react";
import { Check, Link2, Plus, Trash2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Select } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { cn } from "@/lib/utils";
import { formatDate } from "@/lib/format";
import { useAdminLibraries } from "@/hooks/use-admin-libraries";
import { useShareTokens } from "@/hooks/use-admin-settings";
import { useLatestAdditions } from "@/hooks/use-items";
import type { MockShareToken } from "@/hooks/use-admin-settings";
import { strings } from "@/lib/strings";

const STATUS_VARIANT = {
  active: "accent",
  expired: "muted",
  revoked: "destructive",
} as const;

const SCOPE_OPTIONS = [
  { value: "library", label: strings.guest.shareLibrary },
  { value: "item", label: strings.guest.shareOneTitle },
] as const;

type ScopeType = (typeof SCOPE_OPTIONS)[number]["value"];

/** Narrow a raw select value to the scope union (ADR-057: validated, not cast). */
function isScope(value: string): value is ScopeType {
  return SCOPE_OPTIONS.some((option) => option.value === value);
}

/** Share-token management — list, create, revoke (13). */
export function AdminSharesPage() {
  const { data = [] } = useShareTokens();
  // Editable-draft copy of the (mock) server rows: local create/revoke edits
  // live here until the API swap routes them through the cache (ADR-038).
  const [tokens, setTokens] = useState<MockShareToken[]>(data);
  const { data: libraries = [] } = useAdminLibraries();
  const { data: items = [] } = useLatestAdditions();
  const [createOpen, setCreateOpen] = useState(false);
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
    setTokens((current) => [token, ...current]);
    setCreatedLink(`https://media.example.com/share/${token.id}`);
  }

  const activeCount = tokens.filter((token) => token.status === "active").length;

  return (
    <AdminPageLayout
      title={strings.guest.sharesTitle}
      body={strings.guest.sharesBody}
      subline={<p className="text-numeral-data text-accent-sea-glass">{strings.guest.active(activeCount)}</p>}
      actions={
        <Button variant="accent" onClick={() => setCreateOpen(true)} className="gap-2">
          <Plus className="h-4 w-4" aria-hidden="true" />
          {strings.guest.shareTitle}
        </Button>
      }
    >
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>{strings.guest.target}</TableHead>
            <TableHead>{strings.guest.status}</TableHead>
            <TableHead>{strings.guest.expires}</TableHead>
            <TableHead className="text-right">{strings.guest.actions}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {tokens.map((token) => (
            <TableRow key={token.id}>
              <TableCell>
                <span className="block font-medium">{token.target}</span>
                <span className="block text-xs text-on-surface-variant">{token.scopeType}</span>
              </TableCell>
              <TableCell>
                <Badge variant={STATUS_VARIANT[token.status]}>
                  {token.status === "active" ? strings.guest.statusActive : token.status === "expired" ? strings.guest.statusExpired : strings.guest.statusRevoked}
                </Badge>
              </TableCell>
              <TableCell className="text-on-surface-variant">
                {token.expiresAt ? formatDate(token.expiresAt) : strings.guest.never}
              </TableCell>
              <TableCell className="text-right">
                <button
                  type="button"
                  aria-label={`${strings.guest.revoke} ${token.target}`}
                  onClick={() => setTokens((current) => current.map((entry) => (entry.id === token.id ? { ...entry, status: "revoked" } : entry)))}
                  className="rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-error"
                >
                  <Trash2 className="h-4 w-4" />
                </button>
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>

      <Dialog
        open={createOpen}
        onOpenChange={(open) => {
          setCreateOpen(open);
          // Fresh form on every open — the created-link screen must not stick.
          if (!open) setCreatedLink(null);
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
    </AdminPageLayout>
  );
}
