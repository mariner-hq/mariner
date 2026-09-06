import { useNavigate } from "@tanstack/react-router";
import { Loader2, PartyPopper, Users } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { usePartyCreate } from "@/features/party/hooks/use-party-actions";
import { usePartyForItem } from "@/features/party/hooks/use-active-parties";
import { strings } from "@/lib/strings";

/**
 * The item page's watch-together affordance (plan §10.4), beside Play on
 * video items: creates a party when none exists for this item, or links to
 * the existing party's lobby ("Join — N watching"). The visible-party list is
 * polled while the page is open, so a party started elsewhere appears here
 * within the interval.
 */
export function WatchTogetherButton({ itemId }: { itemId: string }) {
  const navigate = useNavigate();
  const party = usePartyForItem(itemId);
  const create = usePartyCreate();

  const handleClick = () => {
    if (party) {
      void navigate({ to: "/party/$id", params: { id: party.id } });
      return;
    }
    create.mutate(itemId, {
      onSuccess: (detail) => void navigate({ to: "/party/$id", params: { id: detail.id } }),
    });
  };

  return (
    <span className="inline-flex flex-col items-start gap-1">
      <Button variant="outline" className="gap-2" onClick={handleClick} disabled={create.isPending}>
        {create.isPending ? (
          <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
        ) : party ? (
          <Users className="h-4 w-4" aria-hidden="true" />
        ) : (
          <PartyPopper className="h-4 w-4" aria-hidden="true" />
        )}
        {party ? strings.party.joinParty(party.seat_count) : strings.party.startParty}
      </Button>
      {create.isError && (
        <span role="alert" className="text-label-md text-error">
          {strings.party.actionFailed}
        </span>
      )}
    </span>
  );
}
