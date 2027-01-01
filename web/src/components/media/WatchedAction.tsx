import { Check, Undo2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { DropdownMenuItem } from "@/components/ui/DropdownMenu";
import { useWatched } from "@/hooks/use-watched";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

export function WatchedAction({ itemId, menu = false, detail }: {
  itemId: string;
  menu?: boolean;
  detail?: components["schemas"]["PlaybackSyncResponse"] | null;
}) {
  const controller = useWatched(itemId, detail);
  return <WatchedButton controller={controller} menu={menu} />;
}

function WatchedButton({ controller, menu }: { controller: ReturnType<typeof useWatched>; menu: boolean }) {
  const { current, pending, retry, select } = controller;
  const watched = current?.state?.completed;
  const Icon = watched ? Undo2 : Check;
  const label = retry ? strings.error.retry : current
    ? <><Icon className="h-4 w-4" aria-hidden="true" />
      {watched ? strings.itemActions.markUnwatched : strings.itemActions.markWatched}</>
    : strings.common.loading;
  const disabled = pending || (!current && !retry);
  return menu
    ? <DropdownMenuItem disabled={disabled} closeOnSelect={!retry} onSelect={select}>{label}</DropdownMenuItem>
    : <Button variant="outline" className="gap-2" disabled={disabled} onClick={select}>{label}</Button>;
}
