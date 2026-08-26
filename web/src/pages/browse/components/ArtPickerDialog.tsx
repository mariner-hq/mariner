import { Check } from "lucide-react";
import { Dialog } from "@/components/ui/Dialog";
import { ArtImage } from "@/components/ui/ArtImage";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { useItemImages, useSelectItemImage } from "@/hooks/use-item-images";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ImageVariantResponse = components["schemas"]["ImageVariantResponse"];

export interface ArtPickerDialogProps {
  itemId: string;
  open: boolean;
  onClose: () => void;
  /** The item's display title — the dialog's accessible description. */
  itemTitle: string;
}

/** One kind's grid: title, variant thumbnails (the selected variant gets a
 *  highlight ring + checkmark), a subtle note when a user override leaves
 *  every variant unselected, and a placeholder frame when the kind has no
 *  variants at all. */
function ArtPickerSection({
  title,
  variants,
  aspect,
  onSelect,
  selecting,
}: {
  title: string;
  variants: ImageVariantResponse[];
  aspect: "poster" | "backdrop";
  onSelect: (imageId: string) => void;
  selecting: boolean;
}) {
  const hasSelected = variants.some((variant) => variant.selected);

  if (variants.length === 0) {
    return (
      <section>
        <h3 className="text-label-md uppercase tracking-wider text-on-surface-variant">{title}</h3>
        <div className="mt-2 flex items-center gap-3">
          <MissingArtwork className={cn("rounded-lg", aspect === "poster" ? "h-20 w-14" : "h-16 w-28")} />
          <p className="text-body-md text-on-surface-variant">{strings.detail.artPickerEmpty}</p>
        </div>
      </section>
    );
  }

  return (
    <section>
      <h3 className="text-label-md uppercase tracking-wider text-on-surface-variant">{title}</h3>
      <div className="mt-2 grid grid-cols-3 gap-3 sm:grid-cols-4">
        {variants.map((variant, index) => (
          <button
            key={variant.id}
            type="button"
            aria-pressed={variant.selected}
            aria-label={strings.detail.artPickerSelectVariant(title, index + 1)}
            onClick={() => onSelect(variant.id)}
            disabled={selecting}
            className={cn(
              "group relative overflow-hidden rounded-xl border-2 border-transparent bg-surface-container transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
              variant.selected && "border-accent-sea-glass",
              aspect === "poster" ? "aspect-[2/3]" : "aspect-video",
            )}
          >
            <ArtImage
              src={variant.url}
              alt=""
              className="h-full w-full object-cover"
              fallback={<MissingArtwork className="h-full w-full" />}
            />
            {variant.selected && (
              <span className="absolute right-1.5 top-1.5 flex h-5 w-5 items-center justify-center rounded-full bg-accent-sea-glass text-on-primary shadow">
                <Check className="h-3 w-3" aria-hidden="true" />
              </span>
            )}
          </button>
        ))}
      </div>
      {!hasSelected && (
        <p className="mt-2 text-label-md text-on-surface-variant">{strings.detail.artPickerCustomArt}</p>
      )}
    </section>
  );
}

/** The art picker (ADR-068 Phase 5): every artwork variant of one item, split
 *  into Posters and Backdrops. Episodes' stills live under the Posters
 *  section as their own block. Selecting a variant PUTs the override and the
 *  dialog stays open — the refetched list moves the highlight. */
export function ArtPickerDialog({ itemId, open, onClose, itemTitle }: ArtPickerDialogProps) {
  // The fetch is gated on `open` — a detail page that never opens the picker
  // makes no images request.
  const { data: variants = [], isPending, isError } = useItemImages(itemId, open);
  const selectImage = useSelectItemImage();

  const posters = variants.filter((variant) => variant.kind === "poster");
  const backdrops = variants.filter((variant) => variant.kind === "backdrop");
  const stills = variants.filter((variant) => variant.kind === "still");

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
      title={strings.detail.artPickerTitle}
      description={itemTitle}
      className="max-w-2xl"
    >
      {isPending ? (
        <p className="text-body-md text-on-surface-variant">{strings.common.loading}</p>
      ) : isError ? (
        <p role="alert" className="text-body-md text-error">
          {strings.error.generic}
        </p>
      ) : (
        <div className="max-h-[65vh] space-y-6 overflow-y-auto pr-1">
          <ArtPickerSection
            title={strings.detail.artPickerPosters}
            variants={posters}
            aspect="poster"
            onSelect={(imageId) => selectImage.mutate({ itemId, imageId })}
            selecting={selectImage.isPending}
          />
          {stills.length > 0 && (
            <ArtPickerSection
              title={strings.detail.artPickerStills}
              variants={stills}
              aspect="backdrop"
              onSelect={(imageId) => selectImage.mutate({ itemId, imageId })}
              selecting={selectImage.isPending}
            />
          )}
          <ArtPickerSection
            title={strings.detail.artPickerBackdrops}
            variants={backdrops}
            aspect="backdrop"
            onSelect={(imageId) => selectImage.mutate({ itemId, imageId })}
            selecting={selectImage.isPending}
          />
          {selectImage.isError && (
            <p role="alert" className="text-label-md text-error">
              {strings.detail.artPickerSelectFailed}
            </p>
          )}
        </div>
      )}
    </Dialog>
  );
}
