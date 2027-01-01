import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { ComingSoonPanel } from "@/components/admin/ComingSoonPanel";

it("explains unavailable features without offering a roadmap", () => {
  render(<ComingSoonPanel />);
  expect(screen.getByRole("heading", { name: "Still in the shipyard" })).toBeVisible();
  expect(screen.getByText("This feature isn't ready to set sail yet.")).toBeVisible();
  expect(screen.queryByRole("button")).not.toBeInTheDocument();
  expect(screen.queryByRole("link")).not.toBeInTheDocument();
});
