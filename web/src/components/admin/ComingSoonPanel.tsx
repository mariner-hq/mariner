import { EmptyState } from "@/components/ui/EmptyState";
import { Link } from "@tanstack/react-router";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/**
 * Honest deferral panel for admin destinations whose feature was never built.
 *
 * Replaces every fake timer / local-state wizard (import, sync, requests,
 * bandwidth, power, screen-time): a real "not available in this build" state
 * with one CTA to the roadmap — never fabricated rows or progress. Renders
 * through the shared `EmptyState` so it looks identical to a regular empty
 * state; only the message differs.
 */
export function ComingSoonPanel({ className }: { className?: string }) {
  return (
    <EmptyState
      className={cn(className)}
      title={strings.admin.comingSoon.title}
      body={strings.admin.comingSoon.body}
      action={<Link to="/roadmap">{strings.admin.comingSoon.roadmap}</Link>}
    />
  );
}
