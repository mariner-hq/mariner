import { useId, type ReactNode } from "react";
import { cn } from "@/lib/utils";

export interface ProfileSectionProps {
  title: string;
  children: ReactNode;
  className?: string;
}

/** A titled card grouping one area of the profile page. */
export function ProfileSection({ title, children, className }: ProfileSectionProps) {
  const headingId = useId();
  return (
    <section
      aria-labelledby={headingId}
      className={cn(
        "rounded-xl border border-outline-variant bg-surface-container-low/60 p-5",
        className,
      )}
    >
      <h2 id={headingId} className="text-headline-md font-headline-md text-on-surface">
        {title}
      </h2>
      <div className="mt-4 space-y-4">{children}</div>
    </section>
  );
}
