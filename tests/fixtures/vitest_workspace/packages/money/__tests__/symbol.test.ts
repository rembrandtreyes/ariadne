import { expect, it } from "vitest";
import { SYMBOL } from "../src/format";

it("is a dollar", () => {
  expect(SYMBOL).toBe("$");
});
