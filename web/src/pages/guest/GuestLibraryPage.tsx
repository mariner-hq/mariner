import { useParams } from "@tanstack/react-router";
import { GuestFrame } from "@/features/guest/components/GuestFrame";
import { GuestLibraryGrid } from "@/features/guest/components/GuestLibraryGrid";
import { strings } from "@/lib/strings";

/** One library's grid for a server-scoped share token. */
export function GuestLibraryPage() {
  const { token, libraryId } = useParams({ from: "/share/$token/library/$libraryId" });
  return (
    <GuestFrame token={token} title={strings.guest.browseTitle}>
      <GuestLibraryGrid token={token} libraryId={libraryId} />
    </GuestFrame>
  );
}
