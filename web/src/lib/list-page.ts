export const PAGE_SIZE = 20;

/** URL pages start at one. Omit the default to keep links canonical. */
export function listPageSearch(search: Record<string, unknown>): { page?: number } {
  const page = Number(search.page);
  return Number.isSafeInteger(page * PAGE_SIZE) && Number.isInteger(page) && page > 1
    ? { page }
    : {};
}
