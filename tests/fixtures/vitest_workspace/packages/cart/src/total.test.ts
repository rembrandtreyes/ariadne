import { expect, it } from "vitest";
import { total } from "./total";

it("adds the prices", () => {
  expect(total([1, 2])).toContain("3");
});
