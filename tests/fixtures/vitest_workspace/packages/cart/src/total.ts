import { format } from "@shop/money";

export function total(prices: number[]): string {
  return format(prices.reduce((sum, price) => sum + price, 0));
}
