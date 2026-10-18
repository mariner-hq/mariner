import { useEffect, useState } from "react";

/** The value after it has stopped changing for `delayMs`. The returned value
 *  starts equal to `value`, so the first render is not artificially delayed. */
export function useDebouncedValue<T>(value: T, delayMs = 300): T {
  const [debounced, setDebounced] = useState(value);

  useEffect(() => {
    const timer = setTimeout(() => setDebounced(value), delayMs);
    return () => clearTimeout(timer);
  }, [value, delayMs]);

  return debounced;
}
