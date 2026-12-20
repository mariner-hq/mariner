import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import { ProviderKeyControl } from "../ProviderKeyControl";
import { strings } from "@/lib/strings";

function renderControl(overrides: Partial<React.ComponentProps<typeof ProviderKeyControl>> = {}) {
  const props: React.ComponentProps<typeof ProviderKeyControl> = {
    id: "tmdb-key",
    label: "TMDb token",
    labelledBy: "tmdb-key-label",
    value: "",
    onChange: vi.fn(),
    state: { status: "idle" },
    onTest: vi.fn(),
    ...overrides,
  };
  render(
    <>
      <label id="tmdb-key-label" htmlFor="tmdb-key">
        TMDb token
      </label>
      <ProviderKeyControl {...props} />
    </>,
  );
  return props;
}

describe("ProviderKeyControl", () => {
  it("associates the input with its label and test button and disables Test while empty", () => {
    const props = renderControl();
    const input = screen.getByLabelText("TMDb token");
    expect(input).toHaveAttribute("aria-labelledby", "tmdb-key-label");
    expect(input).not.toHaveAttribute("aria-invalid");
    const testButton = screen.getByRole("button", { name: strings.providers.testKeyFor("TMDb token") });
    expect(testButton).toBeDisabled();
    expect(props.onTest).not.toHaveBeenCalled();
  });

  it("calls onTest and shows the testing label", () => {
    const props = renderControl({ value: "token", state: { status: "testing" } });
    const testButton = screen.getByRole("button", { name: strings.providers.testKeyFor("TMDb token") });
    expect(testButton).toBeDisabled();
    expect(screen.getByText(strings.providers.testing)).toBeInTheDocument();
    expect(props.onTest).not.toHaveBeenCalled();
  });

  it("renders valid, unverified, invalid and error statuses with aria-describedby", () => {
    renderControl({ value: "token", state: { status: "valid" } });
    const input = screen.getByLabelText("TMDb token");
    expect(screen.getByRole("status")).toHaveTextContent(strings.providers.valid);
    expect(input).toHaveAttribute("aria-describedby", "tmdb-key-status");
  });

  it("marks invalid and save error states with aria-invalid and describes both messages", () => {
    renderControl({
      value: "token",
      state: { status: "invalid", message: "TMDb authentication failed" },
      errorMessage: "Couldn't save this key: rejected",
    });
    const input = screen.getByLabelText("TMDb token");
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAttribute("aria-describedby", "tmdb-key-error tmdb-key-status");
    expect(screen.getByText(strings.providers.invalid("TMDb authentication failed"))).toBeInTheDocument();
    expect(screen.getByText("Couldn't save this key: rejected")).toBeInTheDocument();
  });

  it("surfaces stored rejected and unverified dispositions accessibly", () => {
    renderControl({
      value: "",
      isSet: true,
      storedStatus: "rejected",
    });
    const input = screen.getByLabelText("TMDb token");
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAttribute("aria-describedby", "tmdb-key-stored");
    expect(screen.getByRole("alert")).toHaveTextContent(strings.providers.storedRejected);
  });

  it("renders stored unverified as a non-invalid status", () => {
    renderControl({
      value: "",
      isSet: true,
      storedStatus: "unverified",
    });
    const input = screen.getByLabelText("TMDb token");
    expect(input).not.toHaveAttribute("aria-invalid");
    expect(input).toHaveAttribute("aria-describedby", "tmdb-key-stored");
    expect(screen.getByRole("status")).toHaveTextContent(strings.providers.storedUnverified);
  });

  it("does not show a stored warning for a valid disposition", () => {
    renderControl({ value: "", isSet: true, storedStatus: "valid" });
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
    expect(screen.getByLabelText("TMDb token")).not.toHaveAttribute("aria-describedby");
  });

  it("forwards input changes and test clicks", () => {
    const props = renderControl({ value: "token" });
    fireEvent.change(screen.getByLabelText("TMDb token"), { target: { value: "new" } });
    expect(props.onChange).toHaveBeenCalledWith("new");
    fireEvent.click(screen.getByRole("button", { name: strings.providers.testKeyFor("TMDb token") }));
    expect(props.onTest).toHaveBeenCalledTimes(1);
  });

  it("accepts an optional hint, hidden Clear, and disabled state", () => {
    renderControl({
      value: "",
      isSet: true,
      storedStatus: "valid",
      allowClear: false,
      disabled: true,
      placeholder: strings.common.loading,
      sourceId: "tmdb-key-source",
      hint: "Saving a new key overrides it.",
    });
    const input = screen.getByLabelText("TMDb token");
    expect(input).toBeDisabled();
    expect(input).toHaveAttribute("placeholder", strings.common.loading);
    expect(input).toHaveAttribute("aria-describedby", "tmdb-key-source tmdb-key-hint");
    expect(screen.getByText("Saving a new key overrides it.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.settings.secretClear })).toBeNull();
    expect(
      screen.getByRole("button", { name: strings.providers.testKeyFor("TMDb token") }),
    ).toBeDisabled();
  });
});
