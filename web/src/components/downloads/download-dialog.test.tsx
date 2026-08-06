import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { DownloadDialog } from "@/components/downloads/download-dialog";
import { mockItems } from "@/lib/mock";

describe("DownloadDialog", () => {
  it("shows the item title and quality options", () => {
    render(
      <DownloadDialog
        open={true}
        onOpenChange={() => {}}
        item={mockItems[0]}
        qualities={[{ value: "720p", size: "1.2 GB" }]}
        devices={["Alice's iPhone"]}
      />,
    );
    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Start download" })).toBeInTheDocument();
  });
});
