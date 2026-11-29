import { Avatar } from "@/components/ui/Avatar";
import { Badge } from "@/components/ui/Badge";
import { avatarUrl } from "@/features/profile/lib/avatar-art";
import { profileKindLabel } from "@/features/profile/lib/kind-label";

export interface ProfileHeaderProps {
  displayName: string;
  kind: string;
  avatarKey: string | null;
}

/** The profile page masthead: avatar, viewer name, and persona badge. */
export function ProfileHeader({ displayName, kind, avatarKey }: ProfileHeaderProps) {
  return (
    <header className="flex items-center gap-4">
      <Avatar name={displayName} src={avatarUrl(avatarKey)} size="xl" />
      <div className="min-w-0">
        <h1 className="truncate text-headline-lg font-headline-lg text-on-surface">{displayName}</h1>
        <Badge variant="accent" className="mt-1">
          {profileKindLabel(kind)}
        </Badge>
      </div>
    </header>
  );
}
