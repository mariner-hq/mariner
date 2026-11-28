import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeProvider, useTheme } from "@/features/theming/hooks/use-theme";
import { resolveTheme } from "@/features/theming/lib/resolve";
import { validateThemePackage } from "@/features/theming/lib/schema";

const THEME = resolveTheme(
  validateThemePackage({
    schema: 1,
    id: "test",
    name: "Test",
    tokens: { surface: "#123" },
    layout: { nav: "tiles" },
  }),
);

function Probe() {
  const current = useTheme();
  return <span>{current ? `${current.id}:${current.layout.nav}` : "none"}</span>;
}

afterEach(() => {
  cleanup();
  delete window.__MARINER_THEME__;
  const root = document.documentElement;
  for (const attribute of [
    "data-theme",
    "data-nav",
    "data-density",
    "data-content",
    "data-hero",
    "data-cards",
    "data-motion",
    "data-chrome",
    "data-focus",
    "data-type-scale",
  ]) {
    root.removeAttribute(attribute);
  }
  const stale: string[] = [];
  for (let index = 0; index < root.style.length; index += 1) {
    const property = root.style.item(index);
    if (property.startsWith("--theme-")) stale.push(property);
  }
  for (const property of stale) root.style.removeProperty(property);
});

describe("ThemeProvider", () => {
  it("exposes a provided theme and applies it", () => {
    render(
      <ThemeProvider theme={THEME}>
        <Probe />
      </ThemeProvider>,
    );

    expect(screen.getByText("test:tiles")).toBeInTheDocument();
    expect(document.documentElement.dataset.theme).toBe("test");
    expect(document.documentElement.style.getPropertyValue("--theme-surface")).toBe("#123");
  });

  it("reads the boot manifest when no theme prop is given", () => {
    window.__MARINER_THEME__ = THEME;

    render(
      <ThemeProvider>
        <Probe />
      </ThemeProvider>,
    );

    expect(screen.getByText("test:tiles")).toBeInTheDocument();
    expect(document.documentElement.dataset.nav).toBe("tiles");
  });

  it("exposes null when no theme is available", () => {
    render(
      <ThemeProvider>
        <Probe />
      </ThemeProvider>,
    );

    expect(screen.getByText("none")).toBeInTheDocument();
    expect(document.documentElement.dataset.theme).toBeUndefined();
  });
});
