/** The recurring brand glyph — auth backdrops, empty states, placeholders (§7). */
export function WavePattern({ className, fill = false }: { className?: string; fill?: boolean }) {
  return (
    <svg
      viewBox="0 0 200 60"
      fill="none"
      aria-hidden="true"
      className={className}
      preserveAspectRatio={fill ? "none" : undefined}
    >
      <path d="M0 15 Q 25 5, 50 15 T 100 15 T 150 15 T 200 15" stroke="currentColor" strokeWidth="1.5" />
      <path d="M0 30 Q 25 20, 50 30 T 100 30 T 150 30 T 200 30" stroke="currentColor" strokeWidth="1.5" opacity="0.6" />
      <path d="M0 45 Q 25 35, 50 45 T 100 45 T 150 45 T 200 45" stroke="currentColor" strokeWidth="1.5" opacity="0.35" />
    </svg>
  );
}
