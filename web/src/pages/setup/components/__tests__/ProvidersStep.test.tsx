import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { ProvidersStep, type ProvidersStepProps } from "../ProvidersStep";
import { strings } from "@/lib/strings";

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
});
