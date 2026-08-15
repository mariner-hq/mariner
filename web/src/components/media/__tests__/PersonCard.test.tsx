import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { PersonCard } from "@/components/media/PersonCard";
import { makePerson } from "@/test/factories";
import { strings } from "@/lib/strings";

describe("PersonCard", () => {
  it("renders the name and credit count", () => {
    render(<PersonCard person={makePerson({ name: "Ahmed Hassan", credit_count: 3 })} />);

    expect(screen.getByText("Ahmed Hassan")).toBeInTheDocument();
    expect(screen.getByText(strings.person.credits(3))).toBeInTheDocument();
  });

  it("fires onClick with the person's accessible label", () => {
    const onClick = vi.fn();
    render(<PersonCard person={makePerson({ name: "Ahmed Hassan" })} onClick={onClick} />);

    fireEvent.click(screen.getByRole("button", { name: strings.detail.openPerson("Ahmed Hassan") }));
    expect(onClick).toHaveBeenCalledOnce();
  });

  it("capitalises all-lowercase names while preserving acronyms", () => {
    const { rerender } = render(<PersonCard person={makePerson({ name: "ahmed hassan" })} />);
    expect(screen.getByText("Ahmed Hassan")).toBeInTheDocument();

    rerender(<PersonCard person={makePerson({ name: "RZA" })} />);
    expect(screen.getByText("RZA")).toBeInTheDocument();
  });
});
