import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";

import { LanguageSelect } from "@/pages/admin/settings/LanguageSelect";

describe("LanguageSelect", () => {
  it("summarizes an empty selection", () => {
    render(<LanguageSelect id="l" aria-label="Languages" value={[]} onChange={() => {}} />);
    expect(screen.getByText("Any language")).toBeInTheDocument();
  });

  it("adds a language code on selection", () => {
    const onChange = vi.fn();
    render(<LanguageSelect id="l" aria-label="Languages" value={[]} onChange={onChange} />);
    fireEvent.click(screen.getByRole("button", { name: "Languages" }));
    fireEvent.click(screen.getByRole("button", { name: /English/ }));
    expect(onChange).toHaveBeenCalledWith(["en"]);
  });

  it("removes a selected language", () => {
    const onChange = vi.fn();
    render(<LanguageSelect id="l" aria-label="Languages" value={["en"]} onChange={onChange} />);
    fireEvent.click(screen.getByRole("button", { name: "Languages" }));
    fireEvent.click(screen.getByRole("button", { name: /English/ }));
    expect(onChange).toHaveBeenCalledWith([]);
  });
});
