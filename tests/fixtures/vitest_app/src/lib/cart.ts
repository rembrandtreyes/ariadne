import { add } from "./math";

export interface Item {
  name: string;
  price: number;
}

export function total(items: Item[]): number {
  return items.reduce((sum, item) => add(sum, item.price), 0);
}
