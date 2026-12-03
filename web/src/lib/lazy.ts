import { lazy, type ComponentType, type LazyExoticComponent } from "react";

/** Route-level code splitting; pair with the <Suspense> boundary in the root route. */
export function lazyPage(
  loader: () => Promise<{ default: ComponentType }>,
): LazyExoticComponent<ComponentType> {
  return lazy(loader);
}
