import { useCallback, useEffect, useRef, useState } from "react";
import { usePreferences, useSetPreference } from "@/features/profile/hooks/use-preferences";
import { TOUR_COMPLETION_KEY } from "@/lib/onboarding";
import { TOUR_STEPS } from "../lib/tour-steps";

export interface WelcomeTourState {
  active: boolean;
  stepIndex: number;
  stepCount: number;
  /** The completion write failed; the overlay stays open. */
  saveError: boolean;
  next: () => void;
  back: () => void;
  /** Persist completion (account-scoped) and dismiss. */
  finish: () => void;
}

export function useTourSteps() {
  const [stepIndex, setStepIndex] = useState(0);
  const next = useCallback(() => {
    setStepIndex((current) => Math.min(current + 1, TOUR_STEPS.length - 1));
  }, []);
  const back = useCallback(() => {
    setStepIndex((current) => Math.max(current - 1, 0));
  }, []);
  const reset = useCallback(() => setStepIndex(0), []);
  return { stepIndex, stepCount: TOUR_STEPS.length, next, back, reset };
}

/**
 * First-run tour state: opens once preferences load and the account has not
 * completed it. Completion is written optimistically; a failed write rolls back
 * and reopens the overlay instead of losing the flag.
 */
export function useWelcomeTour(): WelcomeTourState {
  const { data: preferences, isLoading, isError } = usePreferences();
  const setPreference = useSetPreference();
  const { reset, ...steps } = useTourSteps();

  const completed =
    preferences?.find((preference) => preference.key === TOUR_COMPLETION_KEY)?.value === true;
  const active = !isLoading && !isError && preferences !== undefined && !completed;

  // Restart from the first step whenever the tour (re)opens — the hook stays
  // mounted on Home, so a replay would resume on the last step. Skipped on an
  // error rollback so the user keeps their place.
  const wasActive = useRef(false);
  useEffect(() => {
    if (active && !wasActive.current && !setPreference.isError) {
      reset();
    }
    wasActive.current = active;
  }, [active, setPreference.isError, reset]);

  const { mutate } = setPreference;
  const finish = useCallback(() => {
    mutate({ key: TOUR_COMPLETION_KEY, value: true });
  }, [mutate]);

  return {
    active,
    ...steps,
    saveError: setPreference.isError,
    finish,
  };
}
