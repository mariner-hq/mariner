import { useCallback, useEffect, useRef, useState } from "react";
import { useMutation, useMutationState, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { profileKeys } from "@/lib/query-keys";
import { usePreferences } from "@/features/profile/hooks/use-preferences";
import { TOUR_COMPLETION_KEY } from "@/lib/onboarding";
import { TOUR_STEPS } from "../lib/tour-steps";

export interface WelcomeTourState {
  active: boolean;
  stepIndex: number;
  stepCount: number;
  /** Report save failures outside the dismissed dialog. */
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

/** Keep dismissal across Home remounts for this profile until the session cache clears. */
export function useWelcomeTour(profileId: string): WelcomeTourState {
  const { data: preferences, isError } = usePreferences();
  const cache = useQueryClient();
  const mutationKey = profileKeys.tourDismissal(profileId);
  const attempts = useMutationState({
    filters: { mutationKey, exact: true },
    select: (mutation) => mutation.state.status,
  });
  const { mutate } = useMutation({
    mutationKey,
    gcTime: Infinity,
    networkMode: "always",
    retry: false,
    mutationFn: async () => {
      assertOk(await client.me.preferences.update.put(
        TOUR_COMPLETION_KEY, { value: true }, { signal: AbortSignal.timeout(5000) },
      ));
    },
    onSuccess: () => { void cache.invalidateQueries({ queryKey: profileKeys.preferences }); },
  });
  const saveError = attempts.at(-1) === "error";
  const { reset, ...steps } = useTourSteps();
  const active = attempts.length === 0 && !isError &&
    preferences?.find((preference) => preference.key === TOUR_COMPLETION_KEY)?.value === false;
  const wasActive = useRef(false);
  useEffect(() => {
    if (active && !wasActive.current) reset();
    wasActive.current = active;
  }, [active, reset]);

  const finish = useCallback(() => mutate(), [mutate]);
  return { active, ...steps, saveError, finish };
}
