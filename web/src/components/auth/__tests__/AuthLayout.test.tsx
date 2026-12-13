import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { AuthCard, AuthField, AuthLayout } from "@/components/auth/AuthLayout";
import { strings } from "@/lib/strings";

describe("AuthLayout", () => {
  it("renders children and the footer", () => {
    render(
      <AuthLayout>
        <AuthCard icon={<span />} title="Sign in" subtitle="Welcome back">
          <p>form</p>
        </AuthCard>
      </AuthLayout>,
    );
    expect(screen.getByText("Sign in")).toBeInTheDocument();
    expect(screen.getByText("form")).toBeInTheDocument();
    const credits = screen.getByRole("link", { name: strings.about.title });
    expect(credits).toHaveAttribute("href", "/about");
    expect(credits).toHaveAttribute("target", "_blank");
  });
});

describe("AuthField", () => {
  it("marks an invalid field with aria-invalid", () => {
    render(<AuthField id="password" label="Password" icon={<span />} invalid />);
    expect(screen.getByLabelText("Password")).toHaveAttribute("aria-invalid", "true");
  });
});
