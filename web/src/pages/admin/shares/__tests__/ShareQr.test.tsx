import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { strings } from "@/lib/strings";

vi.mock("qrcode.react", () => ({
  QRCodeSVG: ({ value }: { value: string }) => <svg data-testid="qr" data-value={value} />,
}));

import { ShareQr } from "@/pages/admin/shares/ShareQr";

describe("ShareQr", () => {
  it("renders a client-side QR encoder for the share link", async () => {
    render(<ShareQr value="https://media.example/share/abc" />);
    expect(screen.getByRole("img", { name: strings.admin.shares.scanToJoin })).toBeInTheDocument();
    const qr = await screen.findByTestId("qr");
    expect(qr).toHaveAttribute("data-value", "https://media.example/share/abc");
  });
});
