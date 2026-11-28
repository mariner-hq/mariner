import { describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
import { renderWithProvider } from "@/test/render-page";
import { SimpleHero } from "@/components/media/SimpleHero";
import type { CinemaHeroSlide } from "@/components/media/CinemaHero";
import { strings } from "@/lib/strings";

const SLIDE: CinemaHeroSlide = {
  id: "item-1",
  title: "The Silent Void",
  eyebrow: "Sci-Fi",
  meta: "2023 · PG-13",
  overview: "A lone cartographer charts a disappearing sea.",
  artUrl: null,
  playable: true,
  favorited: false,
};

describe("SimpleHero", () => {
  it("renders the static spotlight and wires its actions", () => {
    const onOpen = vi.fn();
    const onPlay = vi.fn();

    renderWithProvider(<SimpleHero slide={SLIDE} onOpen={onOpen} onPlay={onPlay} />);

    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
    expect(screen.getByText("Sci-Fi")).toBeInTheDocument();

    screen.getByRole("button", { name: strings.itemActions.play }).click();
    expect(onPlay).toHaveBeenCalledWith(SLIDE);

    screen.getByRole("button", { name: strings.home.moreInfo }).click();
    expect(onOpen).toHaveBeenCalledWith(SLIDE);
  });

  it("omits the play action for a non-playable slide", () => {
    renderWithProvider(
      <SimpleHero slide={{ ...SLIDE, playable: false }} onOpen={vi.fn()} onPlay={vi.fn()} />,
    );

    expect(screen.queryByRole("button", { name: strings.itemActions.play })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.home.moreInfo })).toBeInTheDocument();
  });
});
