export function applyDiscount(total: number, percent: number): number {
  return total - (total * percent) / 100;
}

export function roundCents(amount: number): number {
  return Math.round(amount * 100) / 100;
}

export function formatPrice(amount: number): string {
  return `$${amount.toFixed(2)}`;
}
