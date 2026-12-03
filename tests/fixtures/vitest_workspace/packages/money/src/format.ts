export const SYMBOL = "$";

export function format(amount: number): string {
  return `${SYMBOL}${amount}`;
}
