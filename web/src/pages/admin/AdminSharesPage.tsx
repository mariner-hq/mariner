import { useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { CreateShareTokenDialog } from "@/components/admin/CreateShareTokenDialog";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { formatDate } from "@/lib/format";
import { useAdminLibraries } from "@/hooks/use-admin-libraries";
import { useShareTokens, type MockShareToken } from "@/hooks/use-admin-settings";
import { useLatestAdditions } from "@/hooks/use-items";
import { strings } from "@/lib/strings";

const STATUS_VARIANT = {
  active: "accent",
  expired: "muted",
  revoked: "destructive",
} as const;

/** Share-token management — list, create, revoke (13). */
export function AdminSharesPage() {
  const { data = [] } = useShareTokens();
  // Editable-draft copy of the (mock) server rows: local create/revoke edits
  // live here until the API swap routes them through the cache (ADR-038).
  const [tokens, setTokens] = useState<MockShareToken[]>(data);
  const { data: libraries = [] } = useAdminLibraries();
  const { data: items = [] } = useLatestAdditions();
  const [createOpen, setCreateOpen] = useState(false);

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

      <CreateShareTokenDialog
        open={createOpen}
        onOpenChange={setCreateOpen}
        libraries={libraries}
        items={items}
        onCreate={(token) => setTokens((current) => [token, ...current])}
      />
    </AdminPageLayout>
  );
}
