import { useNavigate } from "@tanstack/react-router";
import { Loader2, PartyPopper, Users } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { usePartyCreate } from "@/features/party/hooks/use-party-actions";
import { usePartyForItem } from "@/features/party/hooks/use-active-parties";
import { strings } from "@/lib/strings";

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
    <span className="inline-flex max-w-full flex-col items-start gap-1">
      <Button variant="outline" className="min-h-11 max-w-full gap-2 whitespace-normal text-start" onClick={handleClick} disabled={create.isPending}>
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
