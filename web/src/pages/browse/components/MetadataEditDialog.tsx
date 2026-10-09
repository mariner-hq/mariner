import { useState } from "react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { useApplyOverride, useClearOverride, useItemMetadata } from "@/hooks/use-item-metadata";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";

export interface MetadataEditDialogProps {
  itemId: string;
  open: boolean;
  onClose: () => void;
  /** The item's display title — the dialog's accessible description. */
  itemTitle: string;
}

interface EditableField {
  name: "title" | "year" | "runtime" | "overview";
  label: string;
  multiline: boolean;
}

const FIELDS: EditableField[] = [
  { name: "title", label: strings.detail.editTitle, multiline: false },
  { name: "year", label: strings.detail.editYear, multiline: false },
  { name: "runtime", label: strings.detail.editRuntime, multiline: false },
  { name: "overview", label: strings.detail.editOverview, multiline: true },
];

/** One editable field: its current value (override if present, else the
 *  provider value as the baseline/placeholder), a "Customized" marker and a
 *  Clear action when an override exists, and a Save button that only enables
 *  once the value actually changes. The parent remounts this on override
 *  change so the input re-seeds after a save or clear. */
function OverrideField({
  field,
  providerValue,
  overrideValue,
  busy,
  onSave,
  onClear,
}: {
  field: EditableField;
  providerValue: string;
  overrideValue: string | undefined;
  busy: boolean;
  onSave: (value: string) => void;
  onClear: () => void;
}) {
  const baseline = overrideValue ?? providerValue;
  const [value, setValue] = useState(baseline);
  const dirty = value !== baseline;
  const inputId = `metadata-${field.name}`;

  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between gap-2">
        <Label htmlFor={inputId}>{field.label}</Label>
        {overrideValue !== undefined && (
          <Badge variant="outline">{strings.detail.customized}</Badge>
        )}
      </div>
      {field.multiline ? (
        <textarea
          id={inputId}
          value={value}
          placeholder={providerValue}
          rows={4}
          onChange={(event) => setValue(event.target.value)}
          className="flex w-full rounded-md border border-input bg-transparent px-3 py-2 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        />
      ) : (
        <Input
          id={inputId}
          value={value}
          placeholder={providerValue}
          onChange={(event) => setValue(event.target.value)}
        />
      )}
      <div className="flex gap-2">
        <Button
          size="sm"
          variant="outline"
          aria-label={`${strings.detail.save} ${field.label}`}
          disabled={busy || !dirty || value.trim() === ""}
          onClick={() => onSave(value)}
        >
          {strings.detail.save}
        </Button>
        {overrideValue !== undefined && (
          <Button
            size="sm"
            variant="ghost"
            aria-label={`${strings.detail.clear} ${field.label}`}
            disabled={busy}
            onClick={onClear}
          >
            {strings.detail.clear}
          </Button>
        )}
      </div>
    </div>
  );
}

/** The per-field metadata editor (MAR-110): title, year, runtime and overview
 *  overrides layered on top of the provider row. Artwork stays in the separate
 *  art picker. The fetch is gated on `open`. */
export function MetadataEditDialog({ itemId, open, onClose, itemTitle }: MetadataEditDialogProps) {
  const { data, isPending, isError } = useItemMetadata(itemId, open);
  const applyOverride = useApplyOverride(itemId);
  const clearOverride = useClearOverride(itemId);
  const [error, setError] = useState<string | null>(null);

  const overrideFor = (name: EditableField["name"]) =>
    data?.overrides.find((override) => override.field_name === name)?.override_value;

  const providerValue = (name: EditableField["name"]): string => {
    const provider = data?.provider;
    if (!provider) return "";
    switch (name) {
      case "title":
        return provider.title;
      case "year":
        return provider.year != null ? String(provider.year) : "";
      case "runtime":
        return provider.runtime != null ? String(provider.runtime) : "";
      case "overview":
        return provider.overview ?? "";
    }
  };

  const toMessage = (err: unknown) =>
    isApiError(err) ? err.message : strings.common.unknownError;

  const busy = applyOverride.isPending || clearOverride.isPending;

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) onClose();
      }}
      title={strings.detail.editMetadata}
      description={itemTitle}
      className="max-w-xl"
    >
      {isPending ? (
        <p className="text-body-md text-on-surface-variant">{strings.common.loading}</p>
      ) : isError ? (
        <p role="alert" className="text-body-md text-error">
          {strings.error.generic}
        </p>
      ) : (
        <div className="max-h-[65vh] space-y-5 overflow-y-auto pr-1">
          {FIELDS.map((field) => {
            const overrideValue = overrideFor(field.name);
            return (
              <OverrideField
                key={`${field.name}:${overrideValue ?? "provider"}`}
                field={field}
                providerValue={providerValue(field.name)}
                overrideValue={overrideValue}
                busy={busy}
                onSave={(value) => {
                  setError(null);
                  applyOverride.mutate(
                    { fieldName: field.name, value },
                    { onError: (err) => setError(toMessage(err)) },
                  );
                }}
                onClear={() => {
                  setError(null);
                  clearOverride.mutate(field.name, {
                    onError: (err) => setError(toMessage(err)),
                  });
                }}
              />
            );
          })}
          {error && (
            <p role="alert" className="text-label-md text-error">
              {error}
            </p>
          )}
          <div className="flex justify-end">
            <Button variant="ghost" onClick={onClose}>
              {strings.common.closeDialog}
            </Button>
          </div>
        </div>
      )}
    </Dialog>
  );
}
