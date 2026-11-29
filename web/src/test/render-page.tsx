import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, renderHook } from "@testing-library/react";
import type { ReactElement } from "react";
import { ThemeProvider } from "@/features/theming/ThemeProvider";

/** Render a page/component inside a fresh QueryClient and the real theme
 *  context (the boot payload is absent in tests, so it resolves to null).
 *  Pages that read router params/search still need the router harness — this
 *  only supplies the data and appearance providers. */
export function renderWithProvider(ui: ReactElement) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <ThemeProvider>{ui}</ThemeProvider>
    </QueryClientProvider>,
  );
}

/** renderHook inside a fresh QueryClient (/033 §9: every hook gets a
 *  test; the mock-backed hooks return synchronously via initialData). */
export function renderHookWithProvider<Result, Props>(hook: (initialProps: Props) => Result, initialProps?: Props) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return renderHook(hook, {
    initialProps,
    wrapper: ({ children }) => (
      <QueryClientProvider client={queryClient}>
        <ThemeProvider>{children}</ThemeProvider>
      </QueryClientProvider>
    ),
  });
}
