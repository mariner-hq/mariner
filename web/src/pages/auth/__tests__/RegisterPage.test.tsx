import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { RegisterPage } from "../RegisterPage";
import { renderWithProvider } from "@/test/render-page";
import { strings } from "@/lib/strings";

vi.mock("@/hooks/use-auth", () => ({
  useRegister: vi.fn(),
  useRegistrationOpen: vi.fn(),
}));

import { useRegister, useRegistrationOpen } from "@/hooks/use-auth";

const registerMock = vi.mocked(useRegister);
const assignMock = vi.fn();
let originalLocation: Location;

describe("RegisterPage", () => {
  beforeEach(() => {
    assignMock.mockReset();
    vi.mocked(useRegistrationOpen).mockReturnValue({ data: true, isSuccess: true } as never);
    originalLocation = window.location;
    Object.defineProperty(window, "location", { configurable: true, value: { assign: assignMock } });
    registerMock.mockReturnValue({
      mutateAsync: vi.fn(),
      isPending: false,
      error: null,
    } as never);
  });

  afterEach(() => {
    Object.defineProperty(window, "location", { configurable: true, value: originalLocation });
  });

  it("redirects direct visits on a configured server without showing the form", () => {
    vi.mocked(useRegistrationOpen).mockReturnValue({ data: false, isSuccess: true } as never);
    renderWithProvider(<RegisterPage />);
    expect(assignMock).toHaveBeenCalledWith("/login");
    expect(screen.queryByLabelText(strings.auth.password)).not.toBeInTheDocument();
  });

  it("offers retry without guessing eligibility when discovery fails", () => {
    const refetch = vi.fn();
    vi.mocked(useRegistrationOpen).mockReturnValue({ isError: true, refetch } as never);
    renderWithProvider(<RegisterPage />);
    fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));
    expect(refetch).toHaveBeenCalledOnce();
    expect(assignMock).not.toHaveBeenCalled();
  });

  it("explains an unconfirmed registration after losing the connection", () => {
    registerMock.mockReturnValue({ error: new TypeError("offline"), isPending: false } as never);
    renderWithProvider(<RegisterPage />);
    expect(screen.getByText(strings.auth.registrationUnconfirmed)).toBeInTheDocument();
  });

  it("renders the registration form with its title, reassurance, and local-auth note", () => {
    renderWithProvider(<RegisterPage />);
    expect(screen.getByRole("heading", { name: strings.auth.registerTitle })).toBeInTheDocument();
    expect(screen.getByText(strings.auth.registerSubtitle)).toBeInTheDocument();
    expect(screen.getByText(strings.auth.localAuthOnly)).toBeInTheDocument();
  });

  it("shows the password strength hint as the password grows", () => {
    renderWithProvider(<RegisterPage />);
    const password = screen.getByLabelText("Password");

    expect(screen.getByText(strings.auth.passwordMinHint)).toBeInTheDocument();

    fireEvent.change(password, { target: { value: "short" } });
    expect(screen.getByText(strings.auth.passwordStrengthWeak)).toBeInTheDocument();
    expect(screen.getByText(strings.auth.passwordMinHint)).toBeInTheDocument();

    fireEvent.change(password, { target: { value: "ninechars" } });
    expect(screen.getByText(strings.auth.passwordStrengthFair)).toBeInTheDocument();

    fireEvent.change(password, { target: { value: "twelvechars12" } });
    expect(screen.getByText(strings.auth.passwordStrengthStrong)).toBeInTheDocument();
  });

  it("orders display name before username", () => {
    const { container } = renderWithProvider(<RegisterPage />);
    const inputIds = [...container.querySelectorAll("input")].map((input) => input.id);
    expect(inputIds).toEqual(["display-name", "username", "password"]);
  });

  it("submits through the native form mechanism (Enter-to-submit, no key handlers)", async () => {
    const mutateAsync = vi.fn().mockResolvedValue(undefined);
    registerMock.mockReturnValue({
      mutateAsync,
      isPending: false,
      error: null,
    } as never);

    const { container } = renderWithProvider(<RegisterPage />);

    expect(await screen.findByRole("button", { name: strings.auth.register })).toHaveAttribute("type", "submit");

    const form = container.querySelector<HTMLFormElement>("form");
    expect(form).not.toBeNull();
    if (form) fireEvent.submit(form);

    await waitFor(() =>
      expect(mutateAsync).toHaveBeenCalledWith({ username: "", password: "", display_name: null }),
    );
  });

  it("lands the first admin in the setup wizard after registration", async () => {
    registerMock.mockReturnValue({
      mutateAsync: vi.fn().mockResolvedValue(undefined),
      isPending: false,
      error: null,
    } as never);

    const { container } = renderWithProvider(<RegisterPage />);

    fireEvent.change(await screen.findByLabelText(strings.auth.username), { target: { value: "admin" } });
    fireEvent.change(screen.getByLabelText(strings.auth.password), { target: { value: "password123" } });
    const form = container.querySelector<HTMLFormElement>("form");
    expect(form).not.toBeNull();
    if (form) fireEvent.submit(form);

    await waitFor(() => expect(assignMock).toHaveBeenCalledWith("/setup"));
  });
});
