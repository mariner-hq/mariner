import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { themeKeys } from "@/lib/query-keys";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ThemeSummary = components["schemas"]["ThemeSummaryResponse"];
type ImportThemeRequest = components["schemas"]["ImportThemeRequest"];
type SetThemeEngineRequest = components["schemas"]["SetThemeEngineRequest"];
type ThemeEngineResponse = components["schemas"]["ThemeEngineResponse"];

/** Only localize shipped palettes. Uploaded names belong to their authors. */
function displayThemes(themes: ThemeSummary[]): ThemeSummary[] {
  const builtins = new Map(Object.entries(strings.builtinThemes));
  return themes.map((theme) => {
    const copy = theme.source === "builtin" && builtins.get(theme.id);
    return copy ? { ...theme, ...copy } : theme;
  });
}

export function useThemes() {
  return useQuery({
    queryKey: themeKeys.all,
    staleTime: 5 * 60_000,
    queryFn: async () => assertOk(await client.theme.themes.get()),
    select: displayThemes,
  });
}

/** Admin kill switch: pins every viewer to the built-in default. */
export function useThemeEngine() {
  return useQuery({
    queryKey: themeKeys.engine,
    queryFn: async () => assertOk(await client.theme.admin.themes.engine.get()),
  });
}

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

export function useImportTheme() {
  const queryClient = useQueryClient();
  return useMutation<ThemeSummary, unknown, ImportThemeRequest>({
    mutationFn: async (body) => assertOk(await client.theme.admin.themes.import.post(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: themeKeys.all });
    },
  });
}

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

/** The server refuses built-ins and the active package. */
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
