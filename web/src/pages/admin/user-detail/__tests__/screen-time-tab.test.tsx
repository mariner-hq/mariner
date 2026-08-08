import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { ScreenTimeTab } from "../screen-time-tab";
import { strings } from "@/lib/strings";

function renderTab(dailyLimit: number) {
  return render(
    <ScreenTimeTab
      screenEnabled
      setScreenEnabled={vi.fn()}
      dailyLimit={dailyLimit}
      setDailyLimit={vi.fn()}
      windowStart="06:00"
      setWindowStart={vi.fn()}
      windowEnd="22:00"
      setWindowEnd={vi.fn()}
    />,
  );
}

describe("ScreenTimeTab", () => {
  it("renders the seeded daily limit as the selected option", () => {
    renderTab(120);
    const select = screen.getByRole<HTMLSelectElement>("combobox");
    expect(select.value).toBe("120");
  });

  it("handles a 0 limit — \"No limit\" is an option, never a blank select", () => {
    // Regression (round-3): u-admin seeds dailyLimitMinutes 0; a controlled
    // select whose value is missing from the options renders blank.
    renderTab(0);
    const select = screen.getByRole<HTMLSelectElement>("combobox");
    expect(select.value).toBe("0");
    expect(screen.getByRole("option", { name: strings.admin.users.noLimit })).toBeInTheDocument();
  });
});
