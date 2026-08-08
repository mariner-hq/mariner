import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeLibrary, makeDetectedFolder } from "@/test/factories";
import { renderHookWithProvider } from "@/test/render-page";
import {
  useCreateLibrary,
  useDeleteLibrary,
  useDetectedFolders,
  useLibraries,
  useLibrary,
  useUpdateLibrary,
} from "@/hooks/use-libraries";
import { apiOk } from "@/test/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const listGetMock = mocks("libraries.list.get");
const getByIdMock = mocks("libraries.getById.get");
const detectMock = mocks("libraries.detect_folders.get");
const createMock = mocks("libraries.list.post");
const updateMock = mocks("libraries.update.put");
const deleteMock = mocks("libraries.deleteById.delete");

const LIBRARIES = [makeLibrary({ last_scan_at: 1_700_000_000, item_count: 3 })];

const DETECTED = [makeDetectedFolder()];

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
