import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import type { ReactElement } from "react";

/** Render a page/component inside a fresh QueryClient (ADR-031 test pattern).
 *  Pages that read router params/search still need the router harness — this
 *  only supplies the data provider. */
export function renderWithProvider(ui: ReactElement) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<QueryClientProvider client={queryClient}>{ui}</QueryClientProvider>);
}
