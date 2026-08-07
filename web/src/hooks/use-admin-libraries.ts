import { useQuery } from "@tanstack/react-query";
import { mockBackup, mockDuplicates, mockLibraries, mockScanState, mockSchedules, mockStorageHealth } from "@/lib/mock";
import { adminLibraryKeys } from "@/lib/query-keys";

export type { DuplicateGroup, LibrarySchedule } from "@/lib/mock";

export function useAdminLibraries() {
  return useQuery({
    queryKey: adminLibraryKeys.all,
    queryFn: async () => mockLibraries,
    initialData: mockLibraries,
  });
}

export function useLibrarySchedules() {
  return useQuery({
    queryKey: adminLibraryKeys.schedules,
    queryFn: async () => mockSchedules,
    initialData: mockSchedules,
  });
}

export function useScanState() {
  return useQuery({
    queryKey: adminLibraryKeys.scan,
    queryFn: async () => mockScanState,
    initialData: mockScanState,
  });
}

export function useStorageHealth() {
  return useQuery({
    queryKey: adminLibraryKeys.storage,
    queryFn: async () => mockStorageHealth,
    initialData: mockStorageHealth,
  });
}

export function useDuplicates() {
  return useQuery({
    queryKey: adminLibraryKeys.duplicates,
    queryFn: async () => mockDuplicates,
    initialData: mockDuplicates,
  });
}

export function useBackupState() {
  return useQuery({
    queryKey: adminLibraryKeys.backups,
    queryFn: async () => mockBackup,
    initialData: mockBackup,
  });
}
