import { Check, Plus, User } from "lucide-react";
import { useNavigate } from "@tanstack/react-router";
import { Avatar } from "@/components/ui/Avatar";
import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";

interface ProfilesStepProps {
  onFinish: () => void;
}

/**
 * Wizard step 4: admin profile confirmation + placeholder user/profile
 * buttons (disabled — profile creation and invites land with the users API,
 * MAR-091). Purely presentational; the wizard owns navigation.
 */
export function ProfilesStep({ onFinish }: ProfilesStepProps) {
  const navigate = useNavigate();

  return (
    <div className="mt-8 space-y-5">
      <h1 className="text-headline-md font-headline-md text-on-surface">{strings.setup.whoWatches}</h1>
      <div className="flex items-center gap-3 rounded-lg border border-accent-sea-glass/40 bg-accent-sea-glass/10 px-4 py-3">
        <Avatar name={strings.setup.adminProfile} size="lg" />
        <div className="flex-1">
          <p className="font-medium text-on-surface">{strings.setup.adminProfile}</p>
          <p className="text-xs text-on-surface-variant">{strings.shell.atUsername("admin")}</p>
        </div>
        <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />
      </div>
      <div className="flex gap-3">
        {/* Profile creation + invite-by-link land with the users API —
            disabled (not dead buttons) until the swap wires them. */}
        <button type="button" disabled className="flex flex-1 cursor-not-allowed items-center justify-center gap-2 rounded-lg border border-dashed border-outline-variant px-4 py-3 text-sm text-on-surface-variant/60 disabled:opacity-60">
          <Plus className="h-4 w-4" aria-hidden="true" />
          {strings.setup.addProfile}
        </button>
        <button type="button" disabled className="flex flex-1 cursor-not-allowed items-center justify-center gap-2 rounded-lg border border-dashed border-outline-variant px-4 py-3 text-sm text-on-surface-variant/60 disabled:opacity-60">
          <User className="h-4 w-4" aria-hidden="true" />
          {strings.setup.inviteByLink}
        </button>
      </div>
      <Button variant="accent" className="w-full" onClick={() => { onFinish(); void navigate({ to: "/" }); }}>
        {strings.setup.finish}
      </Button>
    </div>
  );
}
