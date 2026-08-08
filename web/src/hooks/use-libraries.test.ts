import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import {
  useCreateLibrary,
  useDeleteLibrary,
  useDetectedFolders,
  useLibraries,
  useLibrary,
  useUpdateLibrary,
} from "@/hooks/use-libraries";
import { client } from "@/lib/client";
import { apiOk } from "@/test/api";

vi.mock("@/lib/client", () => ({
  client: {
    libraries: {
      list: {
        get: vi.fn(),
        post: vi.fn(),
      },
      getById: { get: vi.fn() },
      update: { put: vi.fn() },
      deleteById: { delete: vi.fn() },
      detect_folders: { get: vi.fn() },
    },
  },
}));

const listGetMock = vi.mocked(client.libraries.list.get);
const getByIdMock = vi.mocked(client.libraries.getById.get);
const detectMock = vi.mocked(client.libraries.detect_folders.get);
const createMock = vi.mocked(client.libraries.list.post);
const updateMock = vi.mocked(client.libraries.update.put);
const deleteMock = vi.mocked(client.libraries.deleteById.delete);

const LIBRARIES = [
  {
    id: "lib-1",
    name: "Movies",
    type: "movie",
    path: "/media/movies",
    last_scan_at: 1_700_000_000,
    scan_status: "idle",
    item_count: 3,
    created_at: 0,
    updated_at: 0,
  },
];

const DETECTED = [
  { path: "/media/movies", type: "movie", size_bytes: 100, item_count: 3 },
];

beforeEach(() => {
  listGetMock.mockReset();
  getByIdMock.mockReset();
  detectMock.mockReset();
  createMock.mockReset();
  updateMock.mockReset();
  deleteMock.mockReset();
});

describe("use-libraries hooks", () => {
  it("useLibraries returns the libraries from the API", async () => {
    listGetMock.mockResolvedValue(apiOk(LIBRARIES));

    const { result } = renderHookWithProvider(() => useLibraries());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual(LIBRARIES);
  });

  it("useLibrary resolves one library by id", async () => {
    getByIdMock.mockResolvedValue(apiOk(LIBRARIES[0]));

    const { result } = renderHookWithProvider(() => useLibrary("lib-1"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data?.name).toBe("Movies");
  });

  it("useDetectedFolders returns the detected media folders", async () => {
    detectMock.mockResolvedValue(apiOk(DETECTED));

    const { result } = renderHookWithProvider(() => useDetectedFolders());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual(DETECTED);
  });

  it("useCreateLibrary posts the request body", async () => {
    createMock.mockResolvedValue(apiOk(LIBRARIES[0]));

    const { result } = renderHookWithProvider(() => useCreateLibrary());
    await result.current.mutateAsync({ name: "Movies", type: "movie", path: "/media/movies" });

    expect(createMock).toHaveBeenCalledWith({
      name: "Movies",
      type: "movie",
      path: "/media/movies",
    });
  });

  it("useUpdateLibrary puts the id and body", async () => {
    updateMock.mockResolvedValue(apiOk(LIBRARIES[0]));

    const { result } = renderHookWithProvider(() => useUpdateLibrary());
    await result.current.mutateAsync({ id: "lib-1", body: { name: "Films" } });

    expect(updateMock).toHaveBeenCalledWith("lib-1", { name: "Films" });
  });

  it("useDeleteLibrary deletes by id", async () => {
    deleteMock.mockResolvedValue(apiOk(undefined));

    const { result } = renderHookWithProvider(() => useDeleteLibrary());
    await result.current.mutateAsync("lib-1");

    expect(deleteMock).toHaveBeenCalledWith("lib-1");
  });
});
