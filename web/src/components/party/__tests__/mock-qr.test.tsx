import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { MockQr } from "@/components/party/mock-qr";

describe("MockQr", () => {
  it("renders a deterministic QR-style pattern", () => {
    render(<MockQr seed="pairing-1" />);
    expect(screen.getByRole("img", { name: "Pairing QR code (mock)" })).toBeInTheDocument();
  });
});
