import { useCallback, useMemo, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Button } from "@/components/ui/Button";
import { ToastContext, type ToastAction } from "@/components/ui/use-toast";
import { strings } from "@/lib/strings";

interface ToastItem {
  id: number;
  message: string;
  action?: ToastAction;
}

function subscribeFullscreen(update: () => void) {
  document.addEventListener("fullscreenchange", update);
  return () => document.removeEventListener("fullscreenchange", update);
}

/**
 * App-wide transient notifications. Mounted once at the root so a toast
 * survives navigation; callers use `useToast()` and never own timers.
 */
export function ToastProvider({ children }: { children: ReactNode }) {
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const nextId = useRef(1);

  const show = useCallback((message: string, action?: ToastAction) => {
    const id = nextId.current++;
    setToasts((current) => [...current, { id, message, action }]);
    window.setTimeout(() => {
      setToasts((current) => current.filter((toast) => toast.id !== id));
    }, 6_000);
  }, []);

  const api = useMemo(() => ({ show }), [show]);
  // Only descendants of the fullscreen element remain visible. Move the
  // existing queue with it, preserving each notification's original timeout.
  const fullscreen = useSyncExternalStore(subscribeFullscreen, () => document.fullscreenElement);

  const region = (
    <div className="pointer-events-none fixed inset-x-0 bottom-4 z-50 px-4">
      <div
        role="region"
        aria-label={strings.common.notifications}
        className="ms-auto flex w-80 max-w-full flex-col gap-2"
      >
        {toasts.map((toast) => (
          <div
            key={toast.id}
            role="status"
            className="pointer-events-auto flex items-center justify-between gap-3 rounded-xl border border-outline-variant/40 bg-surface-container-high px-4 py-3 shadow-lg"
          >
            <p className="min-w-0 text-label-md text-on-surface">{toast.message}</p>
            {toast.action && (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => {
                  toast.action?.onClick();
                  setToasts((current) => current.filter((item) => item.id !== toast.id));
                }}
              >
                {toast.action.label}
              </Button>
            )}
          </div>
        ))}
      </div>
    </div>
  );
  return (
    <ToastContext.Provider value={api}>
      {children}
      {fullscreen ? createPortal(region, fullscreen) : region}
    </ToastContext.Provider>
  );
}
