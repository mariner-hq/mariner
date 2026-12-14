import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { ProviderGatewayBanner } from "../ProviderGatewayBanner";
import { strings } from "@/lib/strings";

describe("ProviderGatewayBanner", () => {
  it("renders nothing when idle and clear", () => {
    const { container } = render(<ProviderGatewayBanner pending={false} error={null} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("announces a pending rebuild", () => {
    render(<ProviderGatewayBanner pending error={null} />);
    expect(screen.getByRole("status")).toHaveTextContent(strings.settings.providerGatewayPending);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("shows the rebuild failure as an alert", () => {
    render(
      <ProviderGatewayBanner
        pending={false}
        error="Provider configuration for tmdb was rejected; the previous provider gateway remains active."
      />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("Provider configuration for tmdb was rejected");
  });
});
