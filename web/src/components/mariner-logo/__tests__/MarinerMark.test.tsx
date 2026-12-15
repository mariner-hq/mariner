import { render } from "@testing-library/react";
import { expect, it } from "vitest";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import dark from "../logo.svg?raw";
import light from "../logo-light.svg?raw";
import favicon from "../../../../public/favicon.svg?raw";

function paths(root: ParentNode) {
  return Array.from(root.querySelectorAll("path"), (path) => path.getAttribute("d"));
}

it("keeps the README and browser icon in sync with the app's Port Light silhouette", () => {
  const { container } = render(<MarinerMark />);
  const silhouette = paths(container);
  expect(silhouette).toHaveLength(3);
  for (const asset of [dark, light, favicon]) {
    expect(paths(new DOMParser().parseFromString(asset, "image/svg+xml"))).toEqual(silhouette);
  }
});
