import { describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { ProvidersStep, type ProvidersStepProps } from "../ProvidersStep";
import { strings } from "@/lib/strings";
import type { ProviderKeySnapshotInfo } from "../../use-wizard-providers";

const DEFAULT_KEY_INFO: ProviderKeySnapshotInfo = { isSet: false, source: "default" };

function makeProps(overrides: Partial<ProvidersStepProps> = {}): ProvidersStepProps {
  return {
    tmdbKey: "",
    tvdbKey: "",
    onTmdbKeyChange: vi.fn(),
    onTvdbKeyChange: vi.fn(),
    tmdbState: { status: "idle" },
    tvdbState: { status: "idle" },
    onTestTmdb: vi.fn(),
    onTestTvdb: vi.fn(),
    keyErrors: {},
    tmdbKeyInfo: DEFAULT_KEY_INFO,
    tvdbKeyInfo: DEFAULT_KEY_INFO,
    settingsLoading: false,
    settingsError: false,
    onRetrySettings: vi.fn(),
    tvmazeEnabled: false,
    tvmazeSaving: false,
    tvmazeError: null,
    onTvmazeChange: vi.fn(),
    saving: false,
    onContinue: vi.fn(),
    ...overrides,
  };
}

describe("ProvidersStep", () => {
  it("lists providers grouped by media type with TMDb recommended and keyless providers included", () => {
    const props = makeProps();
    render(<ProvidersStep {...props} />);

    expect(screen.getByRole("heading", { name: strings.setup.providers.title })).toBeInTheDocument();
    const moviesTv = screen.getByRole("region", { name: strings.setup.providers.groups.moviesTv });
    expect(within(moviesTv).getByText(strings.setup.providers.tmdbName)).toBeInTheDocument();
    expect(within(moviesTv).getByText(strings.setup.providers.recommended)).toBeInTheDocument();
    expect(within(moviesTv).getByText(strings.setup.providers.tmdbCredentialType)).toBeInTheDocument();
    const signup = within(moviesTv).getByRole("link", {
      name: strings.setup.providers.tmdbSignupLabel,
    });
    expect(signup).toHaveAttribute("href", strings.setup.providers.tmdbSignupUrl);
    expect(within(moviesTv).getByText(strings.setup.providers.tvdbName)).toBeInTheDocument();
    expect(within(moviesTv).getByText(strings.setup.providers.tvdbBody)).toBeInTheDocument();
    expect(within(moviesTv).getByText(strings.setup.providers.wikipediaName)).toBeInTheDocument();

    const tv = screen.getByRole("region", { name: strings.setup.providers.groups.tv });
    expect(within(tv).getByText(strings.setup.providers.tvmazeName)).toBeInTheDocument();
    expect(within(tv).getByText(strings.setup.providers.tvmazeBody)).toBeInTheDocument();
    expect(
      within(tv).getByRole("switch", { name: strings.setup.providers.tvmazeToggle }),
    ).not.toBeChecked();

    const music = screen.getByRole("region", { name: strings.setup.providers.groups.music });
    expect(within(music).getByText(strings.setup.providers.musicbrainzName)).toBeInTheDocument();
    expect(within(music).getByText(strings.setup.providers.itunesName)).toBeInTheDocument();
    expect(within(music).getAllByText(strings.setup.providers.included)).toHaveLength(2);
  });

  it("wires key inputs, test buttons, and the TVmaze toggle", () => {
    const props = makeProps({ tmdbKey: "tmdb-token" });
    render(<ProvidersStep {...props} />);

    const tmdbInput = screen.getByLabelText(strings.setup.providers.tmdbKeyLabel);
    fireEvent.change(tmdbInput, { target: { value: "new-token" } });
    expect(props.onTmdbKeyChange).toHaveBeenCalledWith("new-token");
    const testButton = screen.getByRole("button", {
      name: strings.providers.testKeyFor(strings.setup.providers.tmdbKeyLabel),
    });
    expect(testButton).toBeEnabled();
    fireEvent.click(testButton);
    expect(props.onTestTmdb).toHaveBeenCalledTimes(1);

    const tvmazeToggle = screen.getByRole("switch", { name: strings.setup.providers.tvmazeToggle });
    fireEvent.click(tvmazeToggle);
    expect(props.onTvmazeChange).toHaveBeenCalledWith(true);
  });

  it("disables the test button when no key is entered", () => {
    render(<ProvidersStep {...makeProps()} />);
    expect(
      screen.getByRole("button", {
        name: strings.providers.testKeyFor(strings.setup.providers.tmdbKeyLabel),
      }),
    ).toBeDisabled();
  });

  it("shows valid, unverified, and rejected key results and save errors", () => {
    const props = makeProps({
      tmdbKey: "token",
      tvdbKey: "tvdb-token",
      tmdbState: { status: "valid" },
      tvdbState: { status: "invalid", message: "TVDb login failed" },
      keyErrors: { tvdb: "TVDb key rejected" },
    });
    render(<ProvidersStep {...props} />);

    expect(screen.getByText(strings.providers.valid)).toBeInTheDocument();
    expect(
      screen.getByText(strings.providers.invalid("TVDb login failed")),
    ).toBeInTheDocument();
    expect(
      screen.getByText(strings.setup.providers.saveFailed("TVDb key rejected")),
    ).toBeInTheDocument();
  });

  it("shows env and file backed keys as set with source badges, stored status, and no Clear control", () => {
    render(
      <ProvidersStep
        {...makeProps({
          tmdbKeyInfo: { isSet: true, source: "env", credentialStatus: "rejected" },
          tvdbKeyInfo: { isSet: true, source: "file", credentialStatus: "unverified" },
        })}
      />,
    );

    const tmdbInput = screen.getByLabelText(strings.setup.providers.tmdbKeyLabel);
    const tvdbInput = screen.getByLabelText(strings.setup.providers.tvdbKeyLabel);
    expect(tmdbInput).toHaveAttribute("placeholder", strings.settings.secretSetPlaceholder);
    expect(tvdbInput).toHaveAttribute("placeholder", strings.settings.secretSetPlaceholder);
    expect(screen.getByText(strings.setup.providers.sourceEnv)).toBeInTheDocument();
    expect(screen.getByText(strings.setup.providers.sourceFile)).toBeInTheDocument();
    expect(tmdbInput.getAttribute("aria-describedby")).toContain("setup-tmdb-key-source");
    expect(tvdbInput.getAttribute("aria-describedby")).toContain("setup-tvdb-key-source");
    expect(screen.getByText(strings.providers.storedRejected)).toBeInTheDocument();
    expect(screen.getByText(strings.providers.storedUnverified)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: strings.settings.secretClear })).toBeNull();
    expect(
      screen.getByRole("button", {
        name: strings.providers.testKeyFor(strings.setup.providers.tmdbKeyLabel),
      }),
    ).toBeDisabled();
    expect(
      screen.getByRole("button", {
        name: strings.providers.testKeyFor(strings.setup.providers.tvdbKeyLabel),
      }),
    ).toBeDisabled();
  });

  it("shows a DB source badge and no stored warning for a valid credential", () => {
    render(
      <ProvidersStep
        {...makeProps({
          tmdbKeyInfo: { isSet: true, source: "db", credentialStatus: "valid" },
        })}
      />,
    );

    expect(screen.getByText(strings.setup.providers.sourceDb)).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("shows the override hint only when drafting over an env or file key", () => {
    const props = makeProps({
      tmdbKey: "replacement",
      tmdbKeyInfo: { isSet: true, source: "env" },
      tvdbKeyInfo: { isSet: true, source: "file" },
    });
    const { rerender } = render(<ProvidersStep {...props} />);

    expect(screen.getByText(strings.setup.providers.overrideEnv)).toBeInTheDocument();
    expect(screen.queryByText(strings.setup.providers.overrideFile)).toBeNull();

    rerender(
      <ProvidersStep
        {...makeProps({
          tvdbKey: "replacement",
          tmdbKeyInfo: { isSet: true, source: "db" },
          tvdbKeyInfo: { isSet: true, source: "file" },
        })}
      />,
    );
    expect(screen.queryByText(strings.setup.providers.overrideEnv)).toBeNull();
    expect(screen.getByText(strings.setup.providers.overrideFile)).toBeInTheDocument();
  });

  it("enables Test only once a replacement draft is entered", () => {
    const props = makeProps({
      tmdbKeyInfo: { isSet: true, source: "env" },
    });
    const { rerender } = render(<ProvidersStep {...props} />);
    const testButton = () =>
      screen.getByRole("button", {
        name: strings.providers.testKeyFor(strings.setup.providers.tmdbKeyLabel),
      });

    expect(testButton()).toBeDisabled();
    rerender(<ProvidersStep {...props} tmdbKey="replacement" />);
    expect(testButton()).toBeEnabled();
    fireEvent.click(testButton());
    expect(props.onTestTmdb).toHaveBeenCalledTimes(1);
  });

  it("shows a checking state and disables key inputs, Test, and Continue while settings load", () => {
    render(
      <ProvidersStep
        {...makeProps({
          settingsLoading: true,
          tmdbKeyInfo: { isSet: true, source: "env", credentialStatus: "valid" },
        })}
      />,
    );

    expect(screen.getByRole("status")).toHaveTextContent(strings.setup.providers.checkingKeys);
    const input = screen.getByLabelText(strings.setup.providers.tmdbKeyLabel);
    expect(input).toBeDisabled();
    expect(input).toHaveAttribute("placeholder", strings.common.loading);
    expect(input).not.toHaveAttribute("placeholder", strings.settings.secretUnsetPlaceholder);
    expect(screen.queryByText(strings.setup.providers.sourceEnv)).toBeNull();
    expect(
      screen.getByRole("button", {
        name: strings.providers.testKeyFor(strings.setup.providers.tmdbKeyLabel),
      }),
    ).toBeDisabled();
    expect(screen.getByRole("button", { name: strings.setup.continue })).toBeDisabled();
  });

  it("shows an inline settings error with Retry and disables provider controls", () => {
    const onRetrySettings = vi.fn();
    render(
      <ProvidersStep
        {...makeProps({
          settingsError: true,
          onRetrySettings,
        })}
      />,
    );

    expect(screen.getByRole("alert")).toHaveTextContent(strings.setup.providers.settingsLoadFailed);
    expect(screen.getByLabelText(strings.setup.providers.tmdbKeyLabel)).toBeDisabled();
    expect(screen.getByLabelText(strings.setup.providers.tmdbKeyLabel)).toHaveAttribute(
      "placeholder",
      strings.setup.providers.settingsUnavailable,
    );
    expect(
      screen.getByRole("button", {
        name: strings.providers.testKeyFor(strings.setup.providers.tmdbKeyLabel),
      }),
    ).toBeDisabled();
    expect(screen.getByRole("button", { name: strings.setup.continue })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));
    expect(onRetrySettings).toHaveBeenCalledTimes(1);
  });

  it("keeps Retry mounted and focused while a retry is pending", async () => {
    let resolveRetry: (() => void) | undefined;
    const retryPromise = new Promise<void>((resolve) => {
      resolveRetry = resolve;
    });
    const onRetrySettings = vi.fn(() => retryPromise);
    const { rerender } = render(
      <ProvidersStep {...makeProps({ settingsError: true, onRetrySettings })} />,
    );
    const retryButton = screen.getByRole("button", { name: strings.error.retry });
    retryButton.focus();
    expect(retryButton).toHaveFocus();

    fireEvent.click(retryButton);
    rerender(
      <ProvidersStep
        {...makeProps({
          settingsLoading: true,
          settingsError: false,
          onRetrySettings,
        })}
      />,
    );

    const pendingRetry = screen.getByRole("button", { name: strings.error.retry });
    expect(pendingRetry).toBeInTheDocument();
    expect(pendingRetry).toHaveAttribute("aria-busy", "true");
    expect(pendingRetry).toHaveFocus();

    await act(async () => {
      resolveRetry?.();
      await retryPromise;
    });
  });
});
