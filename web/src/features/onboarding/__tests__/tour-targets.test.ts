import { afterEach, describe, expect, it, vi } from "vitest";
import { findVisibleTourTarget } from "@/features/onboarding/lib/tour-targets";

describe("findVisibleTourTarget", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    document.body.innerHTML = "";
  });

  it("returns the first laid-out element when a target is rendered more than once", () => {
    const hidden = document.createElement("nav");
    hidden.setAttribute("data-tour", "nav");
    const visible = document.createElement("nav");
    visible.setAttribute("data-tour", "nav");
    document.body.append(hidden, visible);
    vi.spyOn(hidden, "getClientRects").mockReturnValue({ length: 0 } as unknown as DOMRectList);
    vi.spyOn(visible, "getClientRects").mockReturnValue({ length: 1 } as unknown as DOMRectList);

    expect(findVisibleTourTarget("nav")).toBe(visible);
  });

  it("returns null when no element with the target is laid out", () => {
    vi.spyOn(Element.prototype, "getClientRects").mockReturnValue({
      length: 0,
    } as unknown as DOMRectList);
    const hidden = document.createElement("div");
    hidden.setAttribute("data-tour", "search");
    document.body.append(hidden);

    expect(findVisibleTourTarget("search")).toBeNull();
  });
});
