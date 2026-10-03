import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import {
  EASY_READING_KEY,
  EasyReadingProvider,
  useEasyReading,
} from "@/features/profile/hooks/use-easy-reading";
import { FakeLocalStorage } from "@/test/mocks";

function Consumer() {
  const { enabled, toggle } = useEasyReading();
  return (
    <button type="button" onClick={toggle}>
      {enabled ? "on" : "off"}
    </button>
  );
}

describe("EasyReadingProvider", () => {
  it("owns one flag and drives the global data-reading attribute", () => {
    FakeLocalStorage.reset();
    vi.stubGlobal("localStorage", FakeLocalStorage);

    render(
      <EasyReadingProvider>
        <Consumer />
      </EasyReadingProvider>,
    );

    expect(document.documentElement.dataset.reading).toBe("off");
    fireEvent.click(screen.getByRole("button"));
    expect(document.documentElement.dataset.reading).toBe("on");
    expect(FakeLocalStorage.getItem(EASY_READING_KEY)).toBe("on");

    vi.unstubAllGlobals();
  });
});
