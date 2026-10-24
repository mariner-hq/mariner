import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/** Deterministic decorative QR-style pattern (mock — not scannable). */
export function MockQr({ seed, className }: { seed: string; className?: string }) {
  const SIZE = 21;
  let hash = 0;
  for (const char of seed) hash = (hash * 31 + char.charCodeAt(0)) % 1_000_003;
  const cells: boolean[] = [];
  for (let index = 0; index < SIZE * SIZE; index += 1) {
    hash = (hash * 1103515245 + 12345) % 2_147_483_648;
    cells.push(hash % 3 !== 0);
  }
  const finder = (row: number, col: number): boolean => {
    const inFinder = (originRow: number, originCol: number) =>
      row >= originRow && row < originRow + 7 && col >= originCol && col < originCol + 7;
    const ring = (originRow: number, originCol: number) => {
      if (!inFinder(originRow, originCol)) return false;
      const r = row - originRow;
      const c = col - originCol;
      const border = r === 0 || r === 6 || c === 0 || c === 6;
      const core = r >= 2 && r <= 4 && c >= 2 && c <= 4;
      return border || core;
    };
    return ring(0, 0) || ring(0, SIZE - 7) || ring(SIZE - 7, 0);
  };
  return (
    <svg viewBox={`0 0 ${SIZE} ${SIZE}`} className={cn("text-primary-container", className)} role="img" aria-label={strings.remote.pairingQr}>
      {/* White field + black cells is the QR contrast contract — scanners need
          it; the literal white is a deliberate, documented exception to the
          token-only rule. */}
      <rect width={SIZE} height={SIZE} fill="white" />
      {cells.map((filled, index) => {
        const row = Math.floor(index / SIZE);
        const col = index % SIZE;
        const on = filled || finder(row, col);
        // eslint-disable-next-line react/no-array-index-key -- QR cell grid is addressed by cell index
return <rect key={index} x={col} y={row} width={1} height={1} fill={on ? "currentColor" : "white"} />;
      })}
    </svg>
  );
}
