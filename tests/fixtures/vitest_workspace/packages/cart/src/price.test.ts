import { expect, it } from "vitest";
import { format } from "@shop/money";

it("shows a price", () => {
  expect(format(5)).toContain("5");
});
