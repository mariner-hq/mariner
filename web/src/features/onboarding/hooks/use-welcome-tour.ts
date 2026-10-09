import { useCallback, useEffect, useRef, useState } from "react";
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
 * the profile, so it never reappears — on this device or any other. The tour
 * is self-contained (mock UI), so it does not depend on the page having any
 * content — it runs on an empty library too.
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

  // Restart from the first step whenever the tour (re)opens. The hook stays
  // mounted on Home, so without this a replay would resume on the last step.
  // Skipped on an error rollback (the write failed) so the user keeps their
  // place instead of being thrown back to the start.
  const wasActive = useRef(false);
  useEffect(() => {
    if (active && !wasActive.current && !setPreference.isError) {
      setStepIndex(0);
    }
    wasActive.current = active;
  }, [active, setPreference.isError]);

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
