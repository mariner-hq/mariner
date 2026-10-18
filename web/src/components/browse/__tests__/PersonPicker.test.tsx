import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import { PersonPicker } from "@/components/browse/PersonPicker";

const mocks = createClientMocks(clientRef.current!);

beforeEach(() => {
  mocks("search.list.get").mockReset();
  mocks("people.getById.get").mockReset();
  mocks("people.getById.get").mockResolvedValue(
    apiOk({ id: "p-1", name: "Keanu Reeves", credit_count: 1, created_at: 1, updated_at: 1 }),
  );
});

describe("PersonPicker", () => {
  it("searches by name and reports the selected ids", async () => {
    mocks("search.list.get").mockResolvedValue(
      apiOk({
        items: [],
        total: 0,
        offset: 0,
        limit: 8,
        people: [{ id: "p-1", name: "Keanu Reeves", credit_count: 1, created_at: 1, updated_at: 1 }],
      }),
    );
    const onChange = vi.fn();
    renderWithProvider(<PersonPicker selected={[]} onChange={onChange} label="Person" />);

    fireEvent.change(screen.getByLabelText("Person"), { target: { value: "keanu" } });
    fireEvent.click(await screen.findByRole("button", { name: "Keanu Reeves" }));

    expect(onChange).toHaveBeenCalledWith(["p-1"]);
  });

  it("removes a selected person", async () => {
    const onChange = vi.fn();
    renderWithProvider(<PersonPicker selected={["p-1"]} onChange={onChange} label="Person" />);

    // The chip resolves the id to a name, then its remove control removes it.
    expect(await screen.findByText("Keanu Reeves")).toBeInTheDocument();
    fireEvent.click(
      screen.getByRole("button", { name: strings.collections.removePersonNamed("Keanu Reeves") }),
    );
    await waitFor(() => expect(onChange).toHaveBeenCalledWith([]));
  });
});
