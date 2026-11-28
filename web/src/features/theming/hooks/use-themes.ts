import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { themeKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type ThemeSummary = components["schemas"]["ThemeSummaryResponse"];
type ImportThemeRequest = components["schemas"]["ImportThemeRequest"];
type SetThemeEngineRequest = components["schemas"]["SetThemeEngineRequest"];
type ThemeEngineResponse = components["schemas"]["ThemeEngineResponse"];

/** The theme catalog (admin Appearance page). */
export function useThemes() {
  return useQuery({
    queryKey: themeKeys.all,
    staleTime: 5 * 60_000,
    queryFn: async () => assertOk(await client.theme.themes.get()),
  });
}

/** The admin kill switch (pins every viewer to the built-in default). */
export function useThemeEngine() {
  return useQuery({
    queryKey: themeKeys.engine,
    queryFn: async () => assertOk(await client.theme.admin.themes.engine.get()),
  });
}

/** Toggle the kill switch. */
export function useSetThemeEngine() {
  const queryClient = useQueryClient();
  return useMutation<ThemeEngineResponse, unknown, SetThemeEngineRequest>({
    mutationFn: async (body) => assertOk(await client.theme.admin.themes.engine.put(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: themeKeys.all });
      void queryClient.invalidateQueries({ queryKey: themeKeys.engine });
    },
  });
}

/** Import or replace an uploaded theme package. */
export function useImportTheme() {
  const queryClient = useQueryClient();
  return useMutation<ThemeSummary, unknown, ImportThemeRequest>({
    mutationFn: async (body) => assertOk(await client.theme.admin.themes.import.post(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: themeKeys.all });
    },
  });
}

/** Activate one package server-wide. */
export function useActivateTheme() {
  const queryClient = useQueryClient();
  return useMutation<void, unknown, string>({
    mutationFn: async (id) => {
      assertOk(await client.theme.admin.themes.activate.put(id));
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: themeKeys.all });
    },
  });
}

/** Delete an uploaded package (built-ins and the active package are refused). */
export function useDeleteTheme() {
  const queryClient = useQueryClient();
  return useMutation<void, unknown, string>({
    mutationFn: async (id) => {
      assertOk(await client.theme.admin.themes.deleteById.delete(id));
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: themeKeys.all });
    },
  });
}
