import { lazy, type ComponentType, type LazyExoticComponent } from "react";

/** Route-level code splitting : lazy-loads a named-export page
 *  component. Pair with the <Suspense> boundary in the root route. */
export function lazyPage(
  loader: () => Promise<{ default: ComponentType }>,
): LazyExoticComponent<ComponentType> {
  return lazy(loader);
}
