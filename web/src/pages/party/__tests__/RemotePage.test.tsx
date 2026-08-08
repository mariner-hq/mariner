import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import { RemotePage } from "../RemotePage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

describe("RemotePage", () => {
  it("renders the gesture remote with its hint and now-playing card", () => {
    renderWithProvider(<RemotePage />);
    expect(screen.getByText(strings.remote.hint)).toBeInTheDocument();
    expect(screen.getByText(strings.party.nowPlaying)).toBeInTheDocument();
  });
});
