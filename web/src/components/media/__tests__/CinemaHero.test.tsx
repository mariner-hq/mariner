import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { CinemaHero, type CinemaHeroSlide } from "@/components/media/CinemaHero";
import { strings } from "@/lib/strings";

const playable: CinemaHeroSlide = {
  id: "slide-1",
  title: "Wilada Min Alkhawra",
  eyebrow: "Drama",
  meta: "2025 · PG",
  overview: "An epic drama unfolding the ultimate journey of resilience.",
  artUrl: "https://img.example/backdrop.jpg",
  playable: true,
};

const show: CinemaHeroSlide = {
  id: "slide-2",
  title: "A Whole Show",
  artUrl: null,
  playable: false,
};

describe("CinemaHero", () => {
  it("renders the active slide and fires its CTAs", () => {
    const onOpen = vi.fn();
    const onPlay = vi.fn();
    render(<CinemaHero slides={[playable]} onOpen={onOpen} onPlay={onPlay} />);

    expect(screen.getByRole("heading", { name: "Wilada Min Alkhawra" })).toBeInTheDocument();
    expect(screen.getByText("Drama")).toBeInTheDocument();
    expect(screen.getByText("2025 · PG")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.itemActions.play }));
    expect(onPlay).toHaveBeenCalledWith(playable);

    fireEvent.click(screen.getByRole("button", { name: strings.home.moreInfo }));
    expect(onOpen).toHaveBeenCalledWith(playable);
  });

  it("hides the play CTA for whole-show slides", () => {
    render(<CinemaHero slides={[show]} onOpen={vi.fn()} onPlay={vi.fn()} />);

    expect(screen.queryByRole("button", { name: strings.itemActions.play })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.home.moreInfo })).toBeInTheDocument();
  });

  it("navigates between slides with the chevron and the dots", () => {
    const onOpen = vi.fn();
    const onPlay = vi.fn();
    render(<CinemaHero slides={[playable, show]} onOpen={onOpen} onPlay={onPlay} />);

    // The next chevron cycles to the second slide.
    fireEvent.click(screen.getByRole("button", { name: strings.home.heroNext }));
    expect(screen.getByRole("heading", { name: "A Whole Show" })).toBeInTheDocument();

    // Dots navigate directly and mark the active slide.
    fireEvent.click(screen.getByRole("button", { name: strings.home.heroSlide(1) }));
    expect(screen.getByRole("heading", { name: "Wilada Min Alkhawra" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.home.heroSlide(1) })).toHaveAttribute("aria-current", "true");
  });

  it("hides the carousel controls when there is a single slide", () => {
    render(<CinemaHero slides={[playable]} onOpen={vi.fn()} onPlay={vi.fn()} />);

    expect(screen.queryByRole("button", { name: strings.home.heroNext })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.home.heroPrevious })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.home.heroSlide(1) })).not.toBeInTheDocument();
  });
});
