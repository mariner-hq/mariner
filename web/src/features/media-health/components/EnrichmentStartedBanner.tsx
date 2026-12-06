import { Link } from "@tanstack/react-router";
import { X } from "lucide-react";
import { Banner } from "@/components/ui/Banner";
import { strings } from "@/lib/strings";

export function EnrichmentStartedBanner({ onDismiss }: { onDismiss: () => void }) {
  return (
    <Banner variant="info">
      <span className="flex items-center justify-between gap-3">
        <span className="min-w-0">
          {strings.admin.healthReal.queue.started}{" "}
          <Link to="/admin/queue" className="underline underline-offset-2 hover:text-on-surface">
            {strings.admin.healthReal.queue.open}
          </Link>
        </span>
        <button
          type="button"
          aria-label={strings.admin.healthReal.queue.dismiss}
          onClick={onDismiss}
          className="shrink-0 rounded-full p-0.5 transition-colors hover:bg-surface-container"
        >
          <X className="h-4 w-4" />
        </button>
      </span>
    </Banner>
  );
}
