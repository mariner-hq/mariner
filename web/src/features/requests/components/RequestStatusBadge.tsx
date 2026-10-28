import { Badge } from "@/components/ui/Badge";
import {
  requestStatusLabel,
  requestStatusVariant,
} from "@/features/requests/lib/request-utils";

/** Status pill shared by the requester list and the admin inbox. */
export function RequestStatusBadge({ status }: { status: string }) {
  return (
    <Badge variant={requestStatusVariant(status)}>
      {requestStatusLabel(status)}
    </Badge>
  );
}
