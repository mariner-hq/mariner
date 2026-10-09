import { useState } from "react";
import { useNavigate, useParams } from "@tanstack/react-router";
import { Library, Play } from "lucide-react";
import { PosterCard } from "@/components/media/PosterCard";
import { EmptyState } from "@/components/ui/EmptyState";
import { LoadingState } from "@/components/ui/LoadingState";
import { Button } from "@/components/ui/Button";
import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";
import { WavePattern } from "@/components/WavePattern";
import { GuestFrame } from "@/features/guest/components/GuestFrame";
import { GuestLibraryGrid } from "@/features/guest/components/GuestLibraryGrid";
import { useGuestScope } from "@/features/guest/hooks/use-guest";
import { guestInvalidReason } from "@/features/guest/lib/guest-errors";
import { strings } from "@/lib/strings";

/** Public token-scoped guest landing → browse / play. No session. */
export function GuestSharePage() {
  const { token } = useParams({ from: "/share/$token" });
  const navigate = useNavigate();
  const scope = useGuestScope(token);
  const [entered, setEntered] = useState(false);

  if (scope.status === "pending") {
    return <LoadingState label={strings.common.loading} className="min-h-screen" />;
  }

  if (scope.status === "error") {
    const reason = guestInvalidReason(scope.error);
    const title =
      reason === "expired"
        ? strings.guest.expired
        : reason === "revoked"
          ? strings.guest.revoked
          : strings.guest.invalidLink;
    return (
      <div className="maritime-gradient vignette relative flex min-h-screen flex-col items-center justify-center gap-6 overflow-hidden p-6 text-center">
        <WavePattern className="h-16 w-32 text-accent-sea-glass" />
        <EmptyState title={title} body={strings.guest.landingBody} className="min-h-0 py-8" />
      </div>
    );
  }

  const data = scope.data;

  // A single shared title: show it and let the guest play it directly.
  if (data.scope_type === "item" && data.item) {
    const item = data.item;
    return (
      <GuestFrame token={token}>
        <div className="flex flex-col items-center gap-6">
          <div className="w-48">
            <PosterCard
              item={item}
              onClick={() =>
                void navigate({
                  to: "/share/$token/watch/$id",
                  params: { token, id: item.id },
                })
              }
            />
          </div>
          <Button
            variant="accent"
            className="gap-2"
            onClick={() =>
              void navigate({
                to: "/share/$token/watch/$id",
                params: { token, id: item.id },
              })
            }
          >
            <Play className="h-4 w-4 fill-current" aria-hidden="true" />
            {strings.guest.play}
          </Button>
        </div>
      </GuestFrame>
    );
  }

  // The invitation landing before showing the content.
  if (!entered) {
    return (
      <div className="maritime-gradient vignette relative flex min-h-screen flex-col overflow-hidden">
        <div className="pointer-events-none absolute inset-0 opacity-5">
          <WavePattern fill className="h-full w-full text-on-surface" />
        </div>
        <div className="z-10 flex flex-1 flex-col items-center justify-center gap-6 p-6 text-center">
          <div className="flex h-16 w-16 items-center justify-center rounded-full border border-outline-variant/50 bg-primary-container text-accent-sea-glass">
            <MarinerLogo size={40} aria-hidden="true" />
          </div>
          <div>
            <h1 className="text-headline-lg font-headline-lg text-on-surface">
              {strings.guest.landingTitle}
            </h1>
            <p className="mx-auto mt-2 max-w-sm text-body-md text-on-surface-variant">
              {strings.guest.landingBody}
            </p>
          </div>
          <Button variant="accent" className="gap-2" onClick={() => setEntered(true)}>
            <Play className="h-4 w-4 fill-current" aria-hidden="true" />
            {strings.guest.browse}
          </Button>
        </div>
      </div>
    );
  }

  // A whole-server share: pick which library to browse.
  if (data.scope_type === "server") {
    const libraries = data.libraries ?? [];
    return (
      <GuestFrame token={token} title={strings.guest.serverTitle} subtitle={strings.guest.serverBody}>
        <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5">
          {libraries.map((library) => (
            <button
              key={library.id}
              type="button"
              onClick={() =>
                void navigate({
                  to: "/share/$token/library/$libraryId",
                  params: { token, libraryId: library.id },
                })
              }
              className="flex flex-col items-center gap-3 rounded-xl border border-outline-variant/40 bg-surface-container p-5 text-center transition-colors hover:bg-surface-container-high"
            >
              <Library className="h-8 w-8 text-accent-sea-glass" aria-hidden="true" />
              <span className="text-body-md text-on-surface">{library.name}</span>
              <span className="text-label-md text-on-surface-variant">
                {strings.guest.libraryCount(library.item_count)}
              </span>
            </button>
          ))}
        </div>
      </GuestFrame>
    );
  }

  // A shared library.
  return (
    <GuestFrame token={token} title={data.library?.name ?? strings.guest.browseTitle}>
      <GuestLibraryGrid token={token} libraryId={null} />
    </GuestFrame>
  );
}
