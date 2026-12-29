import { createContext } from "react";

/** Allows a shell to version mutable artwork without changing remote URLs. */
export const ArtSourceContext = createContext<(src: string, thumbnail?: boolean) => string>((src) => src);
