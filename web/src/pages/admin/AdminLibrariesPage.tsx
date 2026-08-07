import { Link } from "@tanstack/react-router";
import { Pencil, Plus } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { useAdminLibraries } from "@/hooks/use-admin-libraries";
import { strings } from "@/lib/strings";

/** Admin library list — sources, types, counts, edit (11 libraries list). */
export function AdminLibrariesPage() {
  const { data: libraries = [] } = useAdminLibraries();

  return (
    <AdminPageLayout
      title={strings.admin.nav.libraries}
      body={strings.admin.overview.librariesBody}
      actions={
        <Link to="/admin/libraries/new" search={{ library: undefined }}>
          <Button variant="accent" className="gap-2">
            <Plus className="h-4 w-4" aria-hidden="true" />
            {strings.admin.libraries.add}
          </Button>
        </Link>
      }
    >
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>{strings.admin.libraries.name}</TableHead>
            <TableHead>{strings.admin.libraries.type}</TableHead>
            <TableHead>{strings.admin.libraries.items}</TableHead>
            <TableHead className="text-right">{strings.admin.users.edit}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {libraries.map((library) => (
            <TableRow key={library.id}>
              <TableCell className="font-medium">{library.name}</TableCell>
              <TableCell>
                <Badge variant="muted">{library.type}</Badge>
              </TableCell>
              <TableCell className="text-on-surface-variant">{strings.admin.itemsCount(library.item_count)}</TableCell>
              <TableCell className="text-right">
                <Link
                  to="/admin/libraries/new"
                  search={{ library: library.id }}
                  aria-label={`${strings.admin.libraries.edit} ${library.name}`}
                  className="inline-flex rounded-md p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
                >
                  <Pencil className="h-4 w-4" />
                </Link>
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </AdminPageLayout>
  );
}
