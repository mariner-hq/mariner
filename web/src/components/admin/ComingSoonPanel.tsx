import { EmptyState } from "@/components/ui/EmptyState";
import { strings } from "@/lib/strings";

export function ComingSoonPanel({ className }: { className?: string }) {
  return (
    <EmptyState
      className={className}
      title={strings.admin.comingSoon.title}
      body={strings.admin.comingSoon.body}
    />
  );
}
