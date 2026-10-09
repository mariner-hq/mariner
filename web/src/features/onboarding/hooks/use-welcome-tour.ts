import { useCallback, useState } from "react";
import { usePreferences, useSetPreference } from "@/features/profile/hooks/use-preferences";
import { TOUR_COMPLETION_KEY } from "../lib/tour-preference";
import { TOUR_STEPS } from "../lib/tour-steps";

export interface WelcomeTourState {
  /** True while the overlay should be on screen. */
  active: boolean;
  stepIndex: number;
  stepCount: number;
  next: () => void;
  back: () => void;
  /** Mark the tour seen (persisted, account-scoped) and dismiss it. */
  finish: () => void;
}

/**
 * First-run tour state. The tour opens once the home surface has content and
 * the account has not completed it; finishing or skipping persists completion
 * to the profile, so it never reappears — on this device or any other.
 */
export function useWelcomeTour(enabled: boolean): WelcomeTourState {
  const { data: preferences, isLoading, isError } = usePreferences();
  const setPreference = useSetPreference();
  const [stepIndex, setStepIndex] = useState(0);
  const [dismissed, setDismissed] = useState(false);

  const completed =
    preferences?.find((preference) => preference.key === TOUR_COMPLETION_KEY)?.value === true;
  const active =
    enabled && !isLoading && !isError && preferences !== undefined && !completed && !dismissed;

  const finish = useCallback(() => {
    setDismissed(true);
    setPreference.mutate({ key: TOUR_COMPLETION_KEY, value: true });
  }, [setPreference]);

  const next = useCallback(() => {
    setStepIndex((current) => Math.min(current + 1, TOUR_STEPS.length - 1));
  }, []);

  const back = useCallback(() => {
    setStepIndex((current) => Math.max(current - 1, 0));
  }, []);

  return { active, stepIndex, stepCount: TOUR_STEPS.length, next, back, finish };
}
