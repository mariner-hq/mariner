import { useId, type SVGProps } from "react";
import { cn } from "@/lib/utils";

export interface MarinerSpinnerProps extends SVGProps<SVGSVGElement> {
  /** Size in pixels (applies to width and height) */
  size?: number;
  /** Primary accent color replacement */
  accentColor?: string;
  /** Canvas background fill */
  bgFill?: string;
  /** Speed in seconds for a full wheel rotation */
  speed?: number;
}

export function MarinerSpinner({
  size = 120,
  accentColor = "#14B8A6",
  bgFill = "transparent",
  speed = 4,
  className = "",
  ...props
}: MarinerSpinnerProps) {
  const uid = useId();

  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="100 80 300 250"
      width={size}
      height={size * 0.833}
      className={cn("select-none", className)}
      {...props}
    >
      <defs>
        <radialGradient id={`${uid}-marinerBg`} cx="50%" cy="50%" r="75%">
          <stop offset="0%" stopColor="var(--theme-surface-container-high)" />
          <stop offset="100%" stopColor="var(--theme-surface)" />
        </radialGradient>

        <linearGradient id={`${uid}-seaGlassGrad`} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor="var(--theme-accent-sea-glass)" />
          <stop offset="50%" stopColor={accentColor === "#14B8A6" ? "var(--theme-accent-sea-glass)" : accentColor} />
          <stop offset="100%" stopColor="var(--theme-accent-sea-glass)" />
        </linearGradient>

        <linearGradient id={`${uid}-waveDarkGrad`} x1="0%" y1="100%" x2="100%" y2="0%">
          <stop offset="0%" stopColor="var(--theme-primary-container)" />
          <stop offset="100%" stopColor="var(--theme-surface-container-high)" />
        </linearGradient>

        <linearGradient id={`${uid}-wheelGrad`} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor="var(--theme-on-surface-variant)" />
          <stop offset="50%" stopColor="var(--theme-on-surface-variant)" />
          <stop offset="100%" stopColor="var(--theme-on-surface)" />
        </linearGradient>

        <filter id={`${uid}-marinerShadow`} x="-20%" y="-20%" width="140%" height="140%">
          <feDropShadow dx="0" dy="6" stdDeviation="8" floodColor="var(--theme-on-surface)" floodOpacity="0.25" />
        </filter>

        <style>
          {`
            @keyframes ${uid}-spin {
              from {
                transform: rotate(0deg);
              }
              to {
                transform: rotate(360deg);
              }
            }

            @keyframes ${uid}-waveBob {
              0%, 100% {
                transform: translateY(0px) scale(1);
              }
              50% {
                transform: translateY(-5px) scale(1.02);
              }
            }

            @keyframes ${uid}-pulsePlay {
              0%, 100% {
                transform: scale(1);
                opacity: 0.95;
              }
              50% {
                transform: scale(1.06);
                opacity: 1;
              }
            }

            .${uid}-wheel-rotate {
              animation: ${uid}-spin ${speed}s linear infinite;
              transform-origin: 250px 210px;
            }

            .${uid}-wave-motion {
              animation: ${uid}-waveBob ${speed * 0.75}s ease-in-out infinite;
              transform-origin: 250px 250px;
            }

            .${uid}-play-pulse {
              animation: ${uid}-pulsePlay ${speed * 0.5}s ease-in-out infinite;
              transform-origin: 250px 225px;
            }
          `}
        </style>
      </defs>

      {/* Optional Background Surface */}
      {bgFill !== "transparent" && (
        <rect width="500" height="500" fill={bgFill === "default" ? `url(#${uid}-marinerBg)` : bgFill} />
      )}

      {/* Mark Group */}
      <g transform="translate(0, -15)">
        {/* Animated Ship Wheel */}
        <g
          id={`${uid}-ship-wheel`}
          className={`${uid}-wheel-rotate`}
          stroke={`url(#${uid}-wheelGrad)`}
          fill="none"
          strokeLinecap="round"
          filter={`url(#${uid}-marinerShadow)`}
        >
          <circle cx="250" cy="210" r="82" strokeWidth="8" />
          <circle cx="250" cy="210" r="58" strokeWidth="4" />
          <line x1="250" y1="128" x2="250" y2="292" strokeWidth="5" />
          <line x1="168" y1="210" x2="332" y2="210" strokeWidth="5" />
          <line x1="192" y1="152" x2="308" y2="268" strokeWidth="5" />
          <line x1="308" y1="152" x2="192" y2="268" strokeWidth="5" />
          <path d="M 250,104 C 245,104 245,128 250,128 C 255,128 255,104 250,104 Z" fill={`url(#${uid}-wheelGrad)`} />
          <path d="M 250,292 C 245,292 245,316 250,316 C 255,316 255,292 250,292 Z" fill={`url(#${uid}-wheelGrad)`} />
          <path d="M 144,210 C 144,205 168,205 168,210 C 168,215 144,215 144,210 Z" fill={`url(#${uid}-wheelGrad)`} />
          <path d="M 332,210 C 332,205 356,205 356,210 C 356,215 332,215 332,210 Z" fill={`url(#${uid}-wheelGrad)`} />
          <circle cx="178" cy="138" r="6" fill={`url(#${uid}-wheelGrad)`} />
          <circle cx="322" cy="138" r="6" fill={`url(#${uid}-wheelGrad)`} />
          <circle cx="178" cy="282" r="6" fill={`url(#${uid}-wheelGrad)`} />
          <circle cx="322" cy="282" r="6" fill={`url(#${uid}-wheelGrad)`} />
        </g>

        {/* Animated Waves */}
        <g id={`${uid}-wave-group`} className={`${uid}-wave-motion`} filter={`url(#${uid}-marinerShadow)`}>
          <path d="M 160,255 C 160,200 210,185 240,195 C 220,225 210,250 200,285 C 240,310 290,305 348,240 C 330,295 270,330 200,300 C 165,285 160,265 160,255 Z" fill={`url(#${uid}-waveDarkGrad)`} />
          <path d="M 165,250 C 170,205 215,190 248,205 C 225,230 205,270 235,300 C 275,310 325,280 348,242 C 320,290 260,318 195,292 C 170,280 162,262 165,250 Z" fill="var(--theme-accent-sea-glass)" opacity="0.6" />
          <path d="M 172,245 C 180,215 215,200 242,212 C 220,240 215,265 242,288 C 280,295 320,268 342,245 C 315,280 260,305 200,282 C 180,272 170,258 172,245 Z" fill={`url(#${uid}-seaGlassGrad)`} />
          <path d="M 180,235 C 190,215 220,208 238,220 C 225,238 220,258 245,278 C 275,282 310,260 332,245 C 305,272 258,292 208,272 C 190,262 180,248 180,235 Z" fill="var(--theme-on-media)" opacity="0.8" />
        </g>

        {/* Animated Play Triangle */}
        <g id={`${uid}-play-triangle`} className={`${uid}-play-pulse`} filter={`url(#${uid}-marinerShadow)`}>
          <path d="M 225,180 L 285,217 C 290,220 290,228 285,231 L 225,268 C 218,272 210,267 210,258 L 210,190 C 210,181 218,176 225,180 Z" fill={`url(#${uid}-seaGlassGrad)`} stroke="var(--theme-on-primary)" strokeWidth="3.5" />
          <path d="M 214,192 L 214,256 C 214,260 217,261 220,259 L 275,225" fill="none" stroke="var(--theme-on-media)" strokeWidth="1.5" strokeLinecap="round" opacity="0.4" />
        </g>
      </g>
    </svg>
  );
}
