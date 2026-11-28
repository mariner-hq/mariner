import { strings } from "@/lib/strings";

/** Human label for a profile `kind` token. Unknown kinds fall back to the raw
 *  token so an admin can still see what the server stored. */
const KIND_LABELS: Record<string, string> = {
  standard: strings.profile.kinds.standard,
  kid: strings.profile.kinds.kid,
  grandparent: strings.profile.kinds.grandparent,
};

export function profileKindLabel(kind: string | null | undefined): string {
  if (!kind) return KIND_LABELS.standard;
  return KIND_LABELS[kind] ?? kind;
}
