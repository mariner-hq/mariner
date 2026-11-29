import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { ThemeProvider } from "@/features/theming/ThemeProvider";
import { resolveTheme } from "@/features/theming/lib/resolve";
import { validateThemePackage } from "@/features/theming/lib/schema";

function themeWith(scheme: "dark" | "light") {
  return resolveTheme(
    validateThemePackage({
      schema: 1,
      id: `brand-${scheme}`,
      name: `Brand ${scheme}`,
      tokens: { "color-scheme": scheme },
    }),
  );
}

describe("MarinerMark", () => {
  it("uses the dark-canvas mark by default", () => {
    const { container } = render(
      <ThemeProvider theme={themeWith("dark")}>
        <MarinerMark />
      </ThemeProvider>,
    );
    expect(container.innerHTML).toContain("#14B8A6");
  });

  it("switches to the light-canvas mark for a light package", () => {
    const { container } = render(
      <ThemeProvider theme={themeWith("light")}>
        <MarinerMark />
      </ThemeProvider>,
    );
    expect(container.innerHTML).toContain("#0d9488");
  });
});
