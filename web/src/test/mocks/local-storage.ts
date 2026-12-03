/**
 * Minimal localStorage stand-in: jsdom may not implement it in Vitest's default
 * configuration. Stub it with `vi.stubGlobal("localStorage", FakeLocalStorage)`
 * and reset it between tests.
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

  reset(): void {
    FakeLocalStorage.store.clear();
  },
};
