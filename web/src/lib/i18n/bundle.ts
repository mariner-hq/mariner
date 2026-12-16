import type { Strings } from "./en";

/** Recursive partial whose function leaves keep their exact arity and return
 *  type, so a locale bundle cannot silently drop a parameter. */
type BundleFor<T> = {
  [K in keyof T]?: T[K] extends (...args: infer A) => infer R
    ? (...args: A) => R
    : T[K] extends readonly unknown[]
      ? T[K]
      : T[K] extends object
        ? BundleFor<T[K]>
        : T[K];
};

export type LocaleBundle = BundleFor<Strings>;
