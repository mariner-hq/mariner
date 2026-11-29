import { Switch } from "@/components/ui/Switch";
import { useSetThemeEngine, useThemeEngine } from "@/features/theming/hooks/use-themes";
import { reloadDocument } from "@/lib/navigation";
import { strings } from "@/lib/strings";

/** Admin kill switch: off pins every viewer to the built-in default and
 *  ignores persona/user packages. */
export function ThemeEngineSwitch() {
  const engine = useThemeEngine();
  const setEngine = useSetThemeEngine();
  return (
    <div className="mt-4 flex flex-wrap items-center justify-between gap-3 border-t border-outline-variant/20 pt-4">
      <div className="min-w-0">
        <p className="text-sm font-medium text-on-surface">
          {strings.admin.appearance.engineTitle}
        </p>
        <p className="mt-0.5 text-xs text-on-surface-variant">
          {strings.admin.appearance.engineBody}
        </p>
        {setEngine.isError && (
          <p role="alert" className="mt-1 text-xs text-error">
            {strings.common.unknownError}
          </p>
        )}
      </div>
      <Switch
        checked={engine.data?.enabled ?? true}
        onCheckedChange={(enabled) =>
          setEngine.mutate(
            { enabled },
            // The current document already booted with the old state; only a
            // fresh boot payload can apply the new one.
            { onSuccess: () => reloadDocument() },
          )
        }
        label={strings.admin.appearance.engineTitle}
        disabled={engine.isPending || setEngine.isPending}
      />
    </div>
  );
}
