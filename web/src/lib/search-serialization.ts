/**
 * Router search serialization: URL params are strings (ADR-040/057).
 *
 * The router's default pair coerces every param with `toValue` (so `q=123`
 * arrives as the number 123 and `year_gte=2010` as 2010) and then re-quotes
 * anything parseable, which turns readable state into escapes —
 * `year_gte=2010` becomes `year_gte=%222010%22`. Here each param is written
 * verbatim and read back as the string the URL carried; every route's
 * `validateSearch` is the trust boundary that coerces and rejects (ADR-057).
 */

import { stringifySearchWith } from "@tanstack/react-router";

/** Read every param as the raw string the URL carried. */
export function parseSearch(searchStr: string): Record<string, string> {
  const query = searchStr.startsWith("?") ? searchStr.slice(1) : searchStr;
  const params = new URLSearchParams(query);
  const search: Record<string, string> = {};
  for (const [key, value] of params) search[key] = value;
  return search;
}

/** Write strings verbatim; a non-string value (no route stores one today)
 *  still round-trips through JSON rather than stringifying to "[object]". */
export const stringifySearch = stringifySearchWith((value: unknown) => JSON.stringify(value));
