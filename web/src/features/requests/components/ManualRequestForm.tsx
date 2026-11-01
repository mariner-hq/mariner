import { useId, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Textarea } from "@/components/ui/Textarea";
import {
  useCreateManualRequest,
  type MediaRequest,
} from "@/features/requests/hooks/use-requests";
import {
  REQUEST_DESCRIPTION_MAX,
  REQUEST_TITLE_MAX,
} from "@/features/requests/lib/request-utils";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";

/** The provider-unavailable fallback: a title and optional details. */
export function ManualRequestForm({
  initialTitle = "",
  onCreated,
  onCancel,
}: {
  initialTitle?: string;
  onCreated: (request: MediaRequest) => void;
  onCancel: () => void;
}) {
  const titleId = useId();
  const descriptionId = useId();
  const create = useCreateManualRequest();
  const [title, setTitle] = useState(initialTitle);
  const [description, setDescription] = useState("");
  const [error, setError] = useState<string | null>(null);

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = title.trim();
    if (!trimmed) return;
    setError(null);
    create.mutate(
      {
        title: trimmed,
        description: description.trim() || null,
      },
      {
        onSuccess: onCreated,
        onError: (err) =>
          setError(
            isApiError(err) && err.code === "unprocessable_entity"
              ? err.message
              : strings.requests.genericError,
          ),
      },
    );
  }

  return (
    <form className="space-y-4" onSubmit={submit}>
      <div className="space-y-2">
        <Label htmlFor={titleId}>{strings.requests.manualTitle}</Label>
        <Input
          id={titleId}
          value={title}
          onChange={(event) => setTitle(event.target.value)}
          placeholder={strings.requests.manualTitlePlaceholder}
          maxLength={REQUEST_TITLE_MAX}
          required
        />
      </div>
      <div className="space-y-2">
        <Label htmlFor={descriptionId}>{strings.requests.manualDescription}</Label>
        <Textarea
          id={descriptionId}
          value={description}
          onChange={(event) => setDescription(event.target.value)}
          placeholder={strings.requests.manualDescriptionPlaceholder}
          maxLength={REQUEST_DESCRIPTION_MAX}
        />
      </div>
      {error && (
        <p role="alert" className="text-sm text-error">
          {error}
        </p>
      )}
      <div className="flex justify-end gap-3">
        <Button
          type="button"
          variant="ghost"
          onClick={onCancel}
          disabled={create.isPending}
        >
          {strings.common.cancel}
        </Button>
        <Button type="submit" variant="accent" disabled={!title.trim() || create.isPending}>
          {create.isPending ? strings.requests.sending : strings.requests.sendManual}
        </Button>
      </div>
    </form>
  );
}
