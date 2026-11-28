import { createContext, useContext } from "react";

export interface ToastAction {
  label: string;
  onClick: () => void;
}

export interface ToastApi {
  /** Show a transient message with an optional action (e.g. "View downloads"). */
  show: (message: string, action?: ToastAction) => void;
}

/** Falls back to a no-op outside the provider so isolated component tests and
 *  partial renders never crash on a missing global. */
export const NOOP_TOAST: ToastApi = { show: () => {} };

export const ToastContext = createContext<ToastApi>(NOOP_TOAST);

export function useToast(): ToastApi {
  return useContext(ToastContext);
}
