import { describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";
import { ProviderScoreControl } from "@/components/browse/ProviderScoreControl";

describe("ProviderScoreControl", () => {
  it("emits provider, metric, and threshold changes", () => {
    const onChange = vi.fn();
    renderWithProvider(
      <ProviderScoreControl
        value={{ provider: "tmdb", metric: "user_rating", threshold: "" }}
        onChange={onChange}
      />,
    );

    fireEvent.change(screen.getByLabelText(strings.browse.filterProviderScore), {
      target: { value: "tvdb" },
    });
    expect(onChange).toHaveBeenLastCalledWith({
      provider: "tvdb",
      metric: "user_rating",
      threshold: "",
    });

    fireEvent.change(screen.getByLabelText(strings.browse.scoreMetricLabel), {
      target: { value: "popularity" },
    });
    expect(onChange).toHaveBeenLastCalledWith({
      provider: "tmdb",
      metric: "popularity",
      threshold: "",
    });

    fireEvent.change(screen.getByLabelText(strings.browse.scoreThresholdLabel), {
      target: { value: "80" },
    });
    expect(onChange).toHaveBeenLastCalledWith({
      provider: "tmdb",
      metric: "user_rating",
      threshold: "80",
    });
  });
});
