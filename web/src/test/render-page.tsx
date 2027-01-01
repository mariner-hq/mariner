import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, renderHook } from "@testing-library/react";
import type { ReactElement } from "react";
import { ThemeProvider } from "@/features/theming/ThemeProvider";

/** Render inside a fresh QueryClient and the real theme context (the boot
 *  payload is absent in tests, so it resolves to null). Pages that read router
 *  params/search still need the router harness. */
export function renderWithProvider(ui: ReactElement) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const view = render(
    <QueryClientProvider client={queryClient}>
      <ThemeProvider>{ui}</ThemeProvider>
    </QueryClientProvider>,
  );
  return { ...view, queryClient };
}

/** renderHook inside a fresh QueryClient (every hook gets a test; mock-backed
 *  hooks return synchronously via initialData). */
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
