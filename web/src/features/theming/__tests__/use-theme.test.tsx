import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { ThemeProvider } from "@/features/theming/ThemeProvider";
import {
  useSetThemePreview,
  useTheme,
} from "@/features/theming/hooks/use-theme";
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

const PREVIEW = resolveTheme(
  validateThemePackage({
    schema: 1,
    id: "preview",
    name: "Preview",
    tokens: { surface: "#abc" },
    layout: { nav: "top" },
  }),
);

function Probe() {
  const current = useTheme();
  return <span>{current ? `${current.id}:${current.layout.nav}` : "none"}</span>;
}

function PreviewProbe() {
  const setPreview = useSetThemePreview();
  const current = useTheme();
  return (
    <>
      <button type="button" onClick={() => setPreview(PREVIEW)}>
        Apply preview
      </button>
      <button type="button" onClick={() => setPreview(null)}>
        Reset preview
      </button>
      <span>{current?.id ?? "none"}</span>
    </>
  );
}

afterEach(() => {
  cleanup();
  delete window.__MARINER_THEME__;
  const root = document.documentElement;
  for (const attribute of [
    "data-theme",
    "data-color-scheme",
    "data-nav",
    "data-nav-set",
    "data-targets",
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

  it("applies an admin preview and restores the boot theme", () => {
    render(
      <ThemeProvider theme={THEME}>
        <PreviewProbe />
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Apply preview" }));
    expect(screen.getByText("preview")).toBeInTheDocument();
    expect(document.documentElement.dataset.theme).toBe("preview");
    expect(document.documentElement.dataset.nav).toBe("top");

    fireEvent.click(screen.getByRole("button", { name: "Reset preview" }));
    expect(screen.getByText("test")).toBeInTheDocument();
    expect(document.documentElement.dataset.theme).toBe("test");
  });

  it("restores the boot theme when the preview reuses its id", () => {
    const sameIdPreview = resolveTheme(
      validateThemePackage({
        schema: 1,
        id: "test",
        name: "Test edit",
        tokens: { surface: "#abc" },
        layout: { nav: "top" },
      }),
    );

    function SameIdProbe() {
      const setPreview = useSetThemePreview();
      return (
        <>
          <button type="button" onClick={() => setPreview(sameIdPreview)}>
            Apply same-id preview
          </button>
          <button type="button" onClick={() => setPreview(null)}>
            Stop same-id preview
          </button>
        </>
      );
    }

    render(
      <ThemeProvider theme={THEME}>
        <SameIdProbe />
      </ThemeProvider>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Apply same-id preview" }));
    expect(document.documentElement.dataset.theme).toBe("test");
    expect(document.documentElement.dataset.nav).toBe("top");
    expect(document.documentElement.style.getPropertyValue("--theme-surface")).toBe("#abc");

    fireEvent.click(screen.getByRole("button", { name: "Stop same-id preview" }));
    expect(document.documentElement.dataset.nav).toBe("tiles");
    expect(document.documentElement.style.getPropertyValue("--theme-surface")).toBe("#123");
  });
});
