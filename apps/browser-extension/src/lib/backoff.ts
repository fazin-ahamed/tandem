/** Delay before the next native attempt after `failures` consecutive failures: 5 s, doubling, capped at 5 min. */
export function backoffDelayMs(failures: number): number {
  if (failures <= 0) return 0;
  return Math.min(5 * 60_000, 5_000 * 2 ** (failures - 1));
}
