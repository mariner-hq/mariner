import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { SupportLinks } from "@/components/SupportLinks";
import { strings } from "@/lib/strings";

it("offers only the official GitHub links in isolated tabs", () => {
  render(<SupportLinks />);
  expect(screen.getAllByRole("link")).toHaveLength(2);
  for (const [label, url] of [
    [strings.support.star, "https://github.com/mariner-hq/mariner"],
    [strings.support.sponsor, "https://github.com/sponsors/mariner-hq"],
  ]) {
    const link = screen.getByText(label).closest("a");
    expect(link).toHaveAttribute("href", url);
    expect(link).toHaveAttribute("target", "_blank");
    expect(link).toHaveAttribute("rel", "noopener noreferrer");
  }
});
