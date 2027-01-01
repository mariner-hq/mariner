import { Link } from "@tanstack/react-router";
import { strings } from "@/lib/strings";

interface PageLinksProps {
  to: "/activity" | "/downloads" | "/admin/storage";
  page: number;
  hasMore: boolean;
}

export function PageLinks({ to, page, hasMore }: PageLinksProps) {
  if (page === 1 && !hasMore) return null;
  const labels = strings.admin.healthReal;
  return (
    <nav className="mt-4 flex justify-center gap-6">
      {page > 1 && (
        <Link className="p-2 text-primary underline" to={to} search={page === 2 ? {} : { page: page - 1 }}>
          {labels.prevPage}
        </Link>
      )}
      {hasMore && (
        <Link className="p-2 text-primary underline" to={to} search={{ page: page + 1 }}>
          {labels.nextPage}
        </Link>
      )}
    </nav>
  );
}
