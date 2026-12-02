import { price } from "@/price";

export function invoiceLine(label: string, cents: number): string {
  return label + ": " + price(cents);
}
