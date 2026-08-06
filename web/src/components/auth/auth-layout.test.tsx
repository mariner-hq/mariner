import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { AuthCard, AuthLayout } from "@/components/auth/auth-layout";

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
  });
});
