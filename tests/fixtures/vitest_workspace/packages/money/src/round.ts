export const PLACES = 2;

export function round(amount: number): number {
  const scale = 10 ** PLACES;
  return Math.round(amount * scale) / scale;
}
