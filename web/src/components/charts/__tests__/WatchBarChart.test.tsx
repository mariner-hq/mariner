import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { WatchBarChart } from "@/components/charts/WatchBarChart";

describe("WatchBarChart", () => {
  it("renders an accessible text equivalent for every bucket", () => {
    render(
      <WatchBarChart
        ariaLabel="Watch time"
        data={[
          { key: "2026-07", label: "Jul", seconds: 3600 },
          { key: "2026-06", label: "Jun", seconds: 0 },
        ]}
        formatValue={(seconds) => `${seconds}s`}
      />,
    );

    expect(screen.getByRole("img", { name: "Watch time" })).toBeInTheDocument();
    expect(screen.getByText("Jul")).toBeInTheDocument();
    expect(screen.getByText("3600s")).toBeInTheDocument();
    expect(screen.getByText("Jun")).toBeInTheDocument();
  });
});
