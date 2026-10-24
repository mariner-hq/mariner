import { useId, type SVGProps } from "react";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

export interface MarinerLogoLightProps extends SVGProps<SVGSVGElement> {
  /** Size in pixels (applies to width and height) */
  size?: number;
  /** Whether to render the 'MARINER' typography below the mark */
  showText?: boolean;
  /** Primary accent color replacement (defaults to light sea-glass #0D9488) */
  accentColor?: string;
  /** Canvas background fill (pass 'transparent' for navbar overlay) */
  bgFill?: string;
}

export function MarinerLogoLight({
  size = 120,
  showText = false,
  accentColor = "#0d9488",
  bgFill = "transparent",
  className = "",
  ...props
}: MarinerLogoLightProps) {
  // Unique id prefix per instance — the shell mounts the top-bar and rail
  // logos at the same time, so static ids would collide (the second instance
  // would resolve url(#…) to the first instance's gradients).
  const uid = useId();
  const viewBox = showText ? "0 0 500 500" : "100 80 300 250";

  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox={viewBox}
      width={size}
      height={showText ? size : size * 0.833}
      className={cn("select-none", className)}
      {...props}
    >
      <defs>
        <radialGradient id={`${uid}-marinerBgLight`} cx="50%" cy="50%" r="75%">
          <stop offset="0%" stopColor="#ffffff" />
          <stop offset="100%" stopColor="#f1f5f9" />
        </radialGradient>

        <linearGradient id={`${uid}-seaGlassGradLight`} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor="#14b8a6" />
          <stop offset="50%" stopColor={accentColor} />
          <stop offset="100%" stopColor="#0f766e" />
        </linearGradient>

        <linearGradient id={`${uid}-waveDarkGradLight`} x1="0%" y1="100%" x2="100%" y2="0%">
          <stop offset="0%" stopColor="#1e293b" />
          <stop offset="100%" stopColor="#475569" />
        </linearGradient>

        <linearGradient id={`${uid}-wheelGradLight`} x1="0%" y1="0%" x2="100%" y2="100%">
          <stop offset="0%" stopColor="#334155" />
          <stop offset="50%" stopColor="#64748b" />
          <stop offset="100%" stopColor="#94a3b8" />
        </linearGradient>

        <filter id={`${uid}-marinerShadowLight`} x="-20%" y="-20%" width="140%" height="140%">
          <feDropShadow dx="0" dy="4" stdDeviation="6" floodColor="#0f172a" floodOpacity="0.15" />
        </filter>
      </defs>

      {/* Optional Background Surface */}
      {bgFill !== "transparent" && (
        <rect width="500" height="500" fill={bgFill === "default" ? `url(#${uid}-marinerBgLight)` : bgFill} />
      )}

      {/* Mark Group */}
      <g transform="translate(0, -15)">
        {/* Ship Wheel */}
        <g id={`${uid}-ship-wheel`} stroke={`url(#${uid}-wheelGradLight)`} fill="none" strokeLinecap="round" filter={`url(#${uid}-marinerShadowLight)`}>
          <circle cx="250" cy="210" r="82" strokeWidth="8" />
          <circle cx="250" cy="210" r="58" strokeWidth="4" />
          <line x1="250" y1="128" x2="250" y2="292" strokeWidth="5" />
          <line x1="168" y1="210" x2="332" y2="210" strokeWidth="5" />
          <line x1="192" y1="152" x2="308" y2="268" strokeWidth="5" />
          <line x1="308" y1="152" x2="192" y2="268" strokeWidth="5" />
          <path d="M 250,104 C 245,104 245,128 250,128 C 255,128 255,104 250,104 Z" fill={`url(#${uid}-wheelGradLight)`} />
          <path d="M 250,292 C 245,292 245,316 250,316 C 255,316 255,292 250,292 Z" fill={`url(#${uid}-wheelGradLight)`} />
          <path d="M 144,210 C 144,205 168,205 168,210 C 168,215 144,215 144,210 Z" fill={`url(#${uid}-wheelGradLight)`} />
          <path d="M 332,210 C 332,205 356,205 356,210 C 356,215 332,215 332,210 Z" fill={`url(#${uid}-wheelGradLight)`} />
          <circle cx="178" cy="138" r="6" fill={`url(#${uid}-wheelGradLight)`} />
          <circle cx="322" cy="138" r="6" fill={`url(#${uid}-wheelGradLight)`} />
          <circle cx="178" cy="282" r="6" fill={`url(#${uid}-wheelGradLight)`} />
          <circle cx="322" cy="282" r="6" fill={`url(#${uid}-wheelGradLight)`} />
        </g>

        {/* Waves */}
        <g id={`${uid}-wave-group`} filter={`url(#${uid}-marinerShadowLight)`}>
          <path d="M 160,255 C 160,200 210,185 240,195 C 220,225 210,250 200,285 C 240,310 290,305 348,240 C 330,295 270,330 200,300 C 165,285 160,265 160,255 Z" fill={`url(#${uid}-waveDarkGradLight)`} />
          <path d="M 165,250 C 170,205 215,190 248,205 C 225,230 205,270 235,300 C 275,310 325,280 348,242 C 320,290 260,318 195,292 C 170,280 162,262 165,250 Z" fill="#0f766e" opacity="0.75" />
          <path d="M 172,245 C 180,215 215,200 242,212 C 220,240 215,265 242,288 C 280,295 320,268 342,245 C 315,280 260,305 200,282 C 180,272 170,258 172,245 Z" fill={`url(#${uid}-seaGlassGradLight)`} />
          <path d="M 180,235 C 190,215 220,208 238,220 C 225,238 220,258 245,278 C 275,282 310,260 332,245 C 305,272 258,292 208,272 C 190,262 180,248 180,235 Z" fill="#2dd4bf" opacity="0.9" />
        </g>

        {/* Play Triangle */}
        <g id={`${uid}-play-triangle`} filter={`url(#${uid}-marinerShadowLight)`}>
          <path d="M 225,180 L 285,217 C 290,220 290,228 285,231 L 225,268 C 218,272 210,267 210,258 L 210,190 C 210,181 218,176 225,180 Z" fill={`url(#${uid}-seaGlassGradLight)`} stroke="#0f172a" strokeWidth="3.5" />
          <path d="M 214,192 L 214,256 C 214,260 217,261 220,259 L 275,225" fill="none" stroke="#ffffff" strokeWidth="1.5" strokeLinecap="round" opacity="0.6" />
        </g>
      </g>

      {/* Typography */}
      {showText && (
        <g id={`${uid}-text-group`} textAnchor="middle" fontFamily="Inter, system-ui, sans-serif" filter={`url(#${uid}-marinerShadowLight)`}>
          <text x="250" y="395" fontSize="40" fontWeight="700" fill="#0F172A" letterSpacing="-0.02em">{strings.brand.wordmark}</text>
          <text x="250" y="420" fontSize="12" fontWeight="500" fill="#64748B" letterSpacing="0.05em">{strings.brand.wordmarkTagline}</text>
        </g>
      )}
    </svg>
  );
}
