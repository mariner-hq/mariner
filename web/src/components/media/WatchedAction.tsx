import { Check, Undo2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { DropdownMenuItem } from "@/components/ui/DropdownMenu";
import { useWatched } from "@/hooks/use-watched";
import { strings } from "@/lib/strings";

export function WatchedAction({ itemId, menu = false }: { itemId: string; menu?: boolean }) {
  const { status, pending, toggle } = useWatched(itemId);
  const current = status.data;
  const watched = current?.state?.completed;
  const Icon = watched ? Undo2 : Check;
  const label = current
    ? <><Icon className="h-4 w-4" aria-hidden="true" />
      {watched ? strings.itemActions.markUnwatched : strings.itemActions.markWatched}</>
    : status.isError ? strings.error.retry : strings.common.loading;
  const disabled = pending || (!current && !status.isError);
  const select = () => {
    if (current) toggle(current);
    else void status.refetch();
  };
  return menu
    ? <DropdownMenuItem disabled={disabled} onSelect={select}>{label}</DropdownMenuItem>
    : <Button variant="outline" className="gap-2" disabled={disabled} onClick={select}>{label}</Button>;
}
