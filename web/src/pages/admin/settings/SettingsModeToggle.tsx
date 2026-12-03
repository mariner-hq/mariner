import { useNavigate } from "@tanstack/react-router";
import { Switch } from "@/components/ui/Switch";
import { strings } from "@/lib/strings";

export interface SettingsModeToggleProps {
  simple: boolean;
}

/** Settings header's simple/advanced switch — toggling navigates between the two
 *  Settings routes. The URL is the source of truth, so the mode survives reloads. */
export function SettingsModeToggle({ simple }: SettingsModeToggleProps) {
  const navigate = useNavigate();
  return (
    <div className="flex items-center gap-2.5">
      <span className="text-sm font-medium text-on-surface-variant">{strings.settings.simple.mode}</span>
      <Switch
        checked={simple}
        label={strings.settings.simple.mode}
        onCheckedChange={() => {
          void navigate({ to: simple ? "/admin/settings" : "/admin/settings/simple" });
        }}
      />
    </div>
  );
}
