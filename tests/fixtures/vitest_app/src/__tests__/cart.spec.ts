import { test, expect } from "vitest";
import { total, type Item } from "@/lib/cart";

const items: Item[] = [
  { name: "tea", price: 3 },
  { name: "cake", price: 4 },
];

test.concurrent("totals a cart", async () => {
  expect(total(items)).toBe(7);
});
