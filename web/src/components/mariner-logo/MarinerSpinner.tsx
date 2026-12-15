import type { SVGProps } from "react";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { cn, cssVars } from "@/lib/utils";

export interface MarinerSpinnerProps extends SVGProps<SVGSVGElement> {
  size?: number;
  accentColor?: string;
  bgFill?: string;
  /** Seconds per orbit. */
  speed?: number;
}

/** The bearing circles the tower while its beam pulses in time. */
export function MarinerSpinner({
  size = 64,
  accentColor = "var(--theme-accent-sea-glass)",
  bgFill = "transparent",
  speed = 1.35,
  className,
  ...props
}: MarinerSpinnerProps) {
  return (
    <svg
      viewBox="0 0 64 64"
      width={size}
      height={size}
      fill="none"
      stroke={accentColor}
      strokeWidth="2.5"
      strokeLinecap="round"
      className={cn("select-none", className)}
      {...props}
    >
      {bgFill !== "transparent" && (
        <rect width="64" height="64" rx="32" fill={bgFill === "default" ? "var(--theme-surface)" : bgFill} stroke="none" />
      )}
      <circle cx="32" cy="32" r="29" opacity=".16" />
      <g className="port-light-loader" style={cssVars({ "--orbit-period": `${speed}s` })}>
        <g className="port-light-orbit">
          <path d="M3 32A29 29 0 0 1 43 5.17" />
          <circle cx="50" cy="9.26" r="2" fill={accentColor} stroke="none" />
        </g>
        <MarinerMark x={13} y={13} size={38} fill={accentColor} />
      </g>
    </svg>
  );
}
