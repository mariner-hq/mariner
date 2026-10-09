import { useCallback, useState } from "react";
import { usePreferences, useSetPreference } from "@/features/profile/hooks/use-preferences";
import { TOUR_COMPLETION_KEY } from "@/lib/onboarding";
import { TOUR_STEPS } from "../lib/tour-steps";

export interface WelcomeTourState {
  /** True while the overlay should be on screen. */
  active: boolean;
  stepIndex: number;
  stepCount: number;
  /** True when the completion write failed; the overlay stays open. */
  saveError: boolean;
  next: () => void;
  back: () => void;
  /** Mark the tour seen (persisted, account-scoped) and dismiss it. */
  finish: () => void;
}

/**
 * First-run tour state. The tour opens once the account has not completed it
 * and preferences have loaded; finishing or skipping persists completion to
 * the profile, so it never reappears — on this device or any other.
 *
 * The caller only mounts the tour on a content-bearing surface (HomePage's
 * empty state returns first), so there is no separate `enabled` flag.
 *
 * Completion is written optimistically into the preferences cache, so the
 * overlay closes immediately; a failed write rolls the cache back, which
 * reopens the overlay instead of losing the flag silently.
 */
export function useWelcomeTour(): WelcomeTourState {
  const { data: preferences, isLoading, isError } = usePreferences();
  const setPreference = useSetPreference();
  const [stepIndex, setStepIndex] = useState(0);

  const completed =
    preferences?.find((preference) => preference.key === TOUR_COMPLETION_KEY)?.value === true;
  const active = !isLoading && !isError && preferences !== undefined && !completed;

  const { mutate } = setPreference;
  const finish = useCallback(() => {
    mutate({ key: TOUR_COMPLETION_KEY, value: true });
  }, [mutate]);

  const next = useCallback(() => {
    setStepIndex((current) => Math.min(current + 1, TOUR_STEPS.length - 1));
  }, []);

  const back = useCallback(() => {
    setStepIndex((current) => Math.max(current - 1, 0));
  }, []);

  return {
    active,
    stepIndex,
    stepCount: TOUR_STEPS.length,
    saveError: setPreference.isError,
    next,
    back,
    finish,
  };
}
