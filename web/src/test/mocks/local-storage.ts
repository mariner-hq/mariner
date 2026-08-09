/**
 * Minimal localStorage stand-in: jsdom may not implement it in Vitest's
 * default configuration. Test files that need localStorage can import this
 * instead of copying an inline stub.
 *
 * Usage:
 *   import { FakeLocalStorage } from "@/test/mocks";
 *   beforeEach(() => {
 *     FakeLocalStorage.reset();
 *     vi.stubGlobal("localStorage", FakeLocalStorage);
 *   });
 *   afterEach(() => vi.unstubAllGlobals());
 */

export const FakeLocalStorage = {
  store: new Map<string, string>(),

  getItem(key: string): string | null {
    return FakeLocalStorage.store.get(key) ?? null;
  },

  setItem(key: string, value: string): void {
    FakeLocalStorage.store.set(key, value);
  },

  removeItem(key: string): void {
    FakeLocalStorage.store.delete(key);
  },

  clear(): void {
    FakeLocalStorage.store.clear();
  },

  get length(): number {
    return FakeLocalStorage.store.size;
  },

  key(index: number): string | null {
    return [...FakeLocalStorage.store.keys()][index] ?? null;
  },

  /** Reset store between tests. */
  reset(): void {
    FakeLocalStorage.store.clear();
  },
};
