/** URL params are strings. The router's default pair coerces and then re-quotes
 *  anything parseable, turning `year_gte=2010` into `year_gte=%222010%22`; here
 *  each param round-trips verbatim and `validateSearch` is the trust boundary. */

import { stringifySearchWith } from "@tanstack/react-router";

export function parseSearch(searchStr: string): Record<string, string> {
  const query = searchStr.startsWith("?") ? searchStr.slice(1) : searchStr;
  const params = new URLSearchParams(query);
  const search: Record<string, string> = {};
  for (const [key, value] of params) search[key] = value;
  return search;
}

/** A non-string value still round-trips via JSON, never "[object Object]". */
export const stringifySearch = stringifySearchWith((value: unknown) => JSON.stringify(value));
