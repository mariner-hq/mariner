import { useNavigate } from "@tanstack/react-router";
import { Switch } from "@/components/ui/Switch";
import { strings } from "@/lib/strings";

export interface SettingsModeToggleProps {
  /** True on the simple page (the switch reads "on"). */
  simple: boolean;
}

/** The Settings header's simple/advanced mode switch — toggling navigates
 *  between the two Settings routes (`/admin/settings` and
 *  `/admin/settings/simple`). The URL is the source of truth, so the mode
 *  survives reloads and stays shareable. */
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
