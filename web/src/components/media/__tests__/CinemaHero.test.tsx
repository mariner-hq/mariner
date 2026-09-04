import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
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

/** CinemaHero mounts item-level favorite hearts, which read the query cache —
 *  every render needs a query client (mutation calls aren't fired here). */
function renderHero(slides: CinemaHeroSlide[], overrides: Partial<Parameters<typeof CinemaHero>[0]> = {}) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <CinemaHero
        slides={slides}
        onOpen={vi.fn()}
        onPlay={vi.fn()}
        {...overrides}
      />
    </QueryClientProvider>,
  );
}

describe("CinemaHero", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("renders the active slide and fires its CTAs", () => {
    const onOpen = vi.fn();
    const onPlay = vi.fn();
    renderHero([playable], { onOpen, onPlay });

    expect(screen.getByRole("heading", { name: "Wilada Min Alkhawra" })).toBeInTheDocument();
    expect(screen.getByText("Drama")).toBeInTheDocument();
    expect(screen.getByText("2025 · PG")).toBeInTheDocument();
    // Playable slides carry the quick-favorite heart.
    expect(screen.getByRole("button", { name: strings.itemActions.addFavorite })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: strings.itemActions.play }));
    expect(onPlay).toHaveBeenCalledWith(playable);

    fireEvent.click(screen.getByRole("button", { name: strings.home.moreInfo }));
    expect(onOpen).toHaveBeenCalledWith(playable);
  });

  it("hides the play CTA and the favorite heart for whole-show slides", () => {
    renderHero([show]);

    expect(screen.queryByRole("button", { name: strings.itemActions.play })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.itemActions.addFavorite })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.home.moreInfo })).toBeInTheDocument();
  });

  it("reflects the slide's favorited state on the heart", () => {
    renderHero([{ ...playable, favorited: true }]);

    const heart = screen.getByRole("button", { name: strings.itemActions.removeFavorite });
    expect(heart).toHaveAttribute("aria-pressed", "true");
  });

  it("navigates between slides with the chevron and the dots", () => {
    renderHero([playable, show]);

    // The next chevron cycles to the second slide.
    fireEvent.click(screen.getByRole("button", { name: strings.home.heroNext }));
    expect(screen.getByRole("heading", { name: "A Whole Show" })).toBeInTheDocument();

    // Dots navigate directly and mark the active slide.
    fireEvent.click(screen.getByRole("button", { name: strings.home.heroSlide(1) }));
    expect(screen.getByRole("heading", { name: "Wilada Min Alkhawra" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.home.heroSlide(1) })).toHaveAttribute("aria-current", "true");
  });

  it("hides the carousel controls when there is a single slide", () => {
    renderHero([playable]);

    expect(screen.queryByRole("button", { name: strings.home.heroNext })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.home.heroPrevious })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.home.heroSlide(1) })).not.toBeInTheDocument();
  });

  it("auto-advances every 10 seconds, wrapping endlessly", () => {
    renderHero([playable, show]);
    expect(screen.getByRole("heading", { name: "Wilada Min Alkhawra" })).toBeInTheDocument();

    // 10s later the spotlight has moved on…
    act(() => {
      vi.advanceTimersByTime(10_000);
    });
    expect(screen.getByRole("heading", { name: "A Whole Show" })).toBeInTheDocument();

    // …and another 10s wraps back to the first slide (endless loop).
    act(() => {
      vi.advanceTimersByTime(10_000);
    });
    expect(screen.getByRole("heading", { name: "Wilada Min Alkhawra" })).toBeInTheDocument();
  });

  it("does not auto-advance while the pointer hovers the carousel", () => {
    const { container } = renderHero([playable, show]);
    fireEvent.mouseEnter(container.firstElementChild as HTMLElement);

    vi.advanceTimersByTime(10_000);
    expect(screen.getByRole("heading", { name: "Wilada Min Alkhawra" })).toBeInTheDocument();
  });

  it("loads the slide art eagerly and synchronously (black-frame fix)", () => {
    const { container } = renderHero([playable]);
    const art = container.querySelector("img");
    expect(art).toHaveAttribute("loading", "eager");
    expect(art).toHaveAttribute("decoding", "sync");
  });

  it("stretches portrait art to fill the panel (detail-hero treatment)", () => {
    const { container } = renderHero([playable]);
    const art = [...container.querySelectorAll("img")].find((img) => !img.className.includes("blur"));
    if (!art) throw new Error("expected the slide artwork <img>");

    // A 2:3 poster (400×600) must fill the panel with the WHOLE image
    // visible — stretched (`object-fill`), never zoom-cropped.
    fireImageLoad(art, 400, 600);

    expect(art.className).toContain("object-fill");
    expect(container.querySelectorAll("img").length).toBe(1);
  });

  it("stretches wide backdrops to fill the panel instead of zoom-cropping", () => {
    const { container } = renderHero([playable]);
    const art = [...container.querySelectorAll("img")].find((img) => !img.className.includes("blur"));
    if (!art) throw new Error("expected the slide artwork <img>");

    // A 16:9 backdrop (1600×900) fills the panel as before — no blur fill;
    // a wider-than-16:9 backdrop would otherwise be cover-zoomed.
    fireImageLoad(art, 1600, 900);

    expect(art.className).toContain("object-fill");
    expect(container.querySelectorAll("img").length).toBe(1);
  });
});

/** jsdom never loads real images, so `naturalWidth`/`naturalHeight` stay 0 —
 *  stub them on the element before firing the load event the browser would
 *  fire once the file decodes. */
function fireImageLoad(img: HTMLImageElement, width: number, height: number) {
  Object.defineProperty(img, "naturalWidth", { value: width, configurable: true });
  Object.defineProperty(img, "naturalHeight", { value: height, configurable: true });
  fireEvent.load(img);
}
