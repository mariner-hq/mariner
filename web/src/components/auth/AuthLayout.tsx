import { useState, type InputHTMLAttributes, type ReactNode } from "react";
import { Eye, EyeOff } from "lucide-react";
import { WavePattern } from "@/components/WavePattern";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/** Centered single-card screen over the maritime backdrop. */
export function AuthLayout({ children }: { children: ReactNode }) {
  return (
    <div className="maritime-gradient vignette relative flex min-h-screen flex-col overflow-hidden">
      <div className="pointer-events-none absolute inset-0 opacity-5">
        <WavePattern fill className="h-full w-full text-on-surface" />
      </div>
      <main className="z-10 flex flex-1 items-center justify-center p-gutter-mobile">{children}</main>
      <footer className="relative z-10 mx-auto flex w-full max-w-7xl flex-col items-center justify-between gap-4 border-t border-transparent px-gutter-mobile py-8 md:flex-row md:px-gutter-desktop">
        <p className="text-label-md text-on-surface-variant">{strings.brand.footer}</p>
        <nav className="flex flex-wrap items-center gap-6">
          {/* Repo docs, not served routes — plain text so there are no dead links. */}
          {[strings.brand.footerDocs, strings.brand.footerPrivacy, strings.brand.footerSupport].map((item) => (
            <span
              key={item}
              className="text-label-md text-on-surface-variant"
            >
              {item}
            </span>
          ))}
          <a
            href="/about"
            target="_blank"
            rel="noreferrer noopener"
            className="text-label-md text-on-surface-variant transition-colors hover:text-on-surface"
          >
            {strings.about.title}
          </a>
        </nav>
      </footer>
    </div>
  );
}

export function AuthCard({
  icon,
  title,
  subtitle,
  children,
}: {
  icon: ReactNode;
  title: string;
  subtitle: string;
  children: ReactNode;
}) {
  return (
    <div className="relative flex w-full max-w-md flex-col gap-8 overflow-hidden rounded-xl border border-outline-variant/30 bg-surface-container-high p-8 shadow-2xl">
      <div className="absolute left-0 top-0 h-1 w-full bg-linear-to-r from-transparent via-accent-sea-glass/50 to-transparent" />
      <div className="flex flex-col items-center gap-4 text-center">
        <div className="flex justify-center">{icon}</div>
        <div>
          <h1 className="text-headline-md font-headline-md tracking-tight text-on-surface">{title}</h1>
          <p className="mt-2 text-body-md text-on-surface-variant">{subtitle}</p>
        </div>
      </div>
      {children}
    </div>
  );
}

export interface AuthFieldProps extends InputHTMLAttributes<HTMLInputElement> {
  id: string;
  label: string;
  icon: ReactNode;
  /** Right-aligned next to the label (e.g. "Forgot?"). */
  labelAction?: ReactNode;
  /** Tints the field border and sets `aria-invalid`. */
  invalid?: boolean;
}

export function AuthField({ id, label, icon, labelAction, invalid, className, ...props }: AuthFieldProps) {
  const [visible, setVisible] = useState(false);
  const isPassword = props.type === "password";
  const resolvedType = isPassword && visible ? "text" : props.type;

  return (
    <div className="relative flex flex-col gap-1.5">
      <div className="flex items-baseline justify-between">
        <label htmlFor={id} className="ml-1 text-label-md uppercase tracking-wider text-on-surface-variant">
          {label}
        </label>
        {labelAction}
      </div>
      <div className="input-ring relative rounded-sm transition-shadow duration-200">
        <span className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-on-surface-variant">
          {icon}
        </span>
        <input
          id={id}
          {...props}
          type={resolvedType}
          aria-invalid={invalid}
          className={cn(
            "w-full rounded-sm border border-outline-variant bg-surface-container py-3 pl-10 pr-4 text-body-lg text-on-surface placeholder:text-on-surface-variant transition-colors focus:border-transparent focus:outline-none",
            isPassword && "pr-10",
            invalid && "border-error/60 focus:border-error",
            className,
          )}
        />
        {isPassword && (
          <button
            type="button"
            aria-label={visible ? strings.auth.hidePassword : strings.auth.showPassword}
            onClick={() => setVisible((value) => !value)}
            className="absolute right-3 top-1/2 -translate-y-1/2 text-on-surface-variant transition-colors hover:text-on-surface"
          >
            {visible ? <EyeOff className="h-5 w-5" /> : <Eye className="h-5 w-5" />}
          </button>
        )}
      </div>
    </div>
  );
}
