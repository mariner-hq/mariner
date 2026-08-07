import { useQuery } from "@tanstack/react-query";
import { getLibrary, mockDetectedFolders, mockLibraries } from "@/lib/mock";
import { libraryKeys } from "@/lib/query-keys";

export type { DetectedFolder } from "@/lib/mock";

/** Library list (switcher, admin pages). Mock-backed until the API swap. */
export function useLibraries() {
  return useQuery({
    queryKey: libraryKeys.all,
    queryFn: async () => mockLibraries,
    initialData: mockLibraries,
  });
}

export function useLibrary(id: string) {
  return useQuery({
    queryKey: libraryKeys.detail(id),
    queryFn: async () => getLibrary(id),
    initialData: getLibrary(id),
  });
}

/** Media folders detected for first-run onboarding and the import wizard. */
export function useDetectedFolders() {
  return useQuery({
    queryKey: libraryKeys.detectedFolders,
    queryFn: async () => mockDetectedFolders,
    initialData: mockDetectedFolders,
  });
}
