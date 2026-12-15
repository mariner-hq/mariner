import type { SVGProps } from "react";
import { cn } from "@/lib/utils";

/** Port Light. The play-shaped beam always points right, including in RTL. */
export function MarinerMark({
  size = 120,
  className,
  fill = "var(--theme-accent-sea-glass)",
  ...props
}: SVGProps<SVGSVGElement> & { size?: number }) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 100 100"
      width={size}
      height={size}
      fill={fill}
      stroke="none"
      className={cn("select-none", className)}
      {...props}
    >
      <path d="M17 29 31 16 45 29V33H17ZM21 51H41L46 78H16ZM11 82H52L58 89H5Z" />
      <g className="port-light-beam">
        <path
          fill={`var(--beacon-light, color-mix(in srgb, ${fill} 24%, var(--theme-on-surface)))`}
          d="M25 38H37V46H25Z M47 12 95 39Q99 42 95 45L47 72Z"
        />
        <path d="M47 12 95 39Q97 40 97 42H47Z" />
      </g>
    </svg>
  );
}
