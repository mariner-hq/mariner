/** The persona a profile renders as. Mirrors the backend `ProfileKind`. */
export type PersonaKind = "standard" | "kid" | "grandparent";

/** Narrow a server-provided kind to a known persona, defaulting to standard
 *  . */
export function asPersonaKind(kind: string | null | undefined): PersonaKind {
  return kind === "kid" || kind === "grandparent" ? kind : "standard";
}
