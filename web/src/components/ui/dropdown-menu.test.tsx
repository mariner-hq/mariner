import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/dropdown-menu";

function renderMenu(items = ["Play", "Download"]) {
  render(
    <DropdownMenu label="More" trigger={<span>⋯</span>}>
      {items.map((item) => (
        <DropdownMenuItem key={item} onSelect={vi.fn()}>
          {item}
        </DropdownMenuItem>
      ))}
    </DropdownMenu>,
  );
}

describe("DropdownMenu", () => {
  it("opens on trigger click and shows items", () => {
    render(
      <DropdownMenu label="More" trigger={<span>⋯</span>}>
        <DropdownMenuItem onSelect={vi.fn()}>Play</DropdownMenuItem>
      </DropdownMenu>,
    );
    expect(screen.queryByText("Play")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "More" }));
    expect(screen.getByText("Play")).toBeInTheDocument();
  });

  it("moves focus into the menu on open", () => {
    renderMenu();
    fireEvent.click(screen.getByRole("button", { name: "More" }));
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Play" }));
  });

  it("selecting an item fires onSelect and closes the menu", () => {
    const onSelect = vi.fn();
    render(
      <DropdownMenu label="More" trigger={<span>⋯</span>}>
        <DropdownMenuItem onSelect={onSelect}>Play</DropdownMenuItem>
      </DropdownMenu>,
    );
    fireEvent.click(screen.getByRole("button", { name: "More" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Play" }));

    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("closes on Escape and returns focus to the trigger", () => {
    renderMenu();
    const trigger = screen.getByRole("button", { name: "More" });
    fireEvent.click(trigger);

    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "Escape" });

    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(document.activeElement).toBe(trigger);
  });

  it("navigates items with arrow keys", () => {
    renderMenu();
    fireEvent.click(screen.getByRole("button", { name: "More" }));
    const [play, download] = screen.getAllByRole("menuitem");

    fireEvent.keyDown(play, { key: "ArrowDown" });
    expect(document.activeElement).toBe(download);

    fireEvent.keyDown(download, { key: "ArrowUp" });
    expect(document.activeElement).toBe(play);
  });

  it("closes when a pointerdown lands outside the menu", () => {
    renderMenu();
    fireEvent.click(screen.getByRole("button", { name: "More" }));
    expect(screen.getByRole("menu")).toBeInTheDocument();

    fireEvent.mouseDown(document.body);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("wraps around with Home/End and from the last item", () => {
    renderMenu();
    fireEvent.click(screen.getByRole("button", { name: "More" }));
    const [play, download] = screen.getAllByRole("menuitem");

    // The handler navigates from document.activeElement, not the event target.
    download.focus();
    fireEvent.keyDown(download, { key: "ArrowDown" });
    expect(document.activeElement).toBe(play);

    fireEvent.keyDown(play, { key: "End" });
    expect(document.activeElement).toBe(download);

    fireEvent.keyDown(download, { key: "Home" });
    expect(document.activeElement).toBe(play);
  });

  it("closes on Tab and moves focus to the next element after the trigger", () => {
    render(
      <>
        <button type="button">Before</button>
        <DropdownMenu label="More" trigger={<span>⋯</span>}>
          <DropdownMenuItem onSelect={vi.fn()}>Play</DropdownMenuItem>
        </DropdownMenu>
        <button type="button">After</button>
      </>,
    );
    fireEvent.click(screen.getByRole("button", { name: "More" }));

    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "Tab" });

    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    // Focus continues from where the trigger sits — it must not jump back to
    // the start of the document (the "Before" button).
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "After" }));
  });

  it("supports checked menuitemcheckbox items", () => {
    render(
      <DropdownMenu label="More" trigger={<span>⋯</span>}>
        <DropdownMenuItem onSelect={vi.fn()} checked={true}>
          Easy Reading
        </DropdownMenuItem>
      </DropdownMenu>,
    );
    fireEvent.click(screen.getByRole("button", { name: "More" }));
    const item = screen.getByRole("menuitemcheckbox", { name: "Easy Reading" });
    expect(item).toHaveAttribute("aria-checked", "true");
  });
});
