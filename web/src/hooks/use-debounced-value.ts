import { useEffect, useState } from "react";

/** Debounce a rapidly changing value (e.g. a search box) so dependent
 *  queries settle after the user pauses typing. */
export function useDebouncedValue<T>(value: T, delayMs = 300): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const id = setTimeout(() => setDebounced(value), delayMs);
    return () => clearTimeout(id);
  }, [value, delayMs]);
  return debounced;
}
