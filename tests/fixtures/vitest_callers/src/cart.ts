import { price } from "@/price";

export function cartTotal(items: number[]): string {
  return price(items.reduce((sum, item) => sum + item, 0));
}
