import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { strings } from "@/lib/strings";

interface HomeEmptyStateProps {
  hasLibraries: boolean;
  hasItems: boolean;
  isAdmin: boolean;
  onNavigate: (destination: "/admin/health" | "/admin/settings" | "/admin/libraries") => void;
}

export function HomeEmptyState({ hasLibraries, hasItems, isAdmin, onNavigate }: HomeEmptyStateProps) {
  if (hasItems) {
    return (
      <EmptyState
        title={strings.home.emptyNoArtTitle}
        body={isAdmin ? strings.home.emptyNoArtManageBody : strings.home.emptyNoArtViewerBody}
        action={isAdmin && (
          <div className="flex flex-wrap justify-center gap-2">
            <Button variant="accent" onClick={() => onNavigate("/admin/health")}>{strings.home.emptyNoArtHealth}</Button>
            <Button variant="outline" onClick={() => onNavigate("/admin/settings")}>{strings.home.emptyNoArtProviders}</Button>
          </div>
        )}
      />
    );
  }

  const action = hasLibraries ? strings.home.emptyGoToLibraries : strings.home.emptyAction;
  const body = hasLibraries
    ? strings.home.emptyNoItems
    : isAdmin ? strings.home.emptyBody : strings.home.emptyAskOwner;

  return (
    <EmptyState
      title={hasLibraries ? strings.home.emptyNoItemsTitle : strings.home.emptyTitle}
      body={body}
      action={isAdmin && (
        <Button variant="accent" onClick={() => onNavigate("/admin/libraries")}>{action}</Button>
      )}
    />
  );
}
