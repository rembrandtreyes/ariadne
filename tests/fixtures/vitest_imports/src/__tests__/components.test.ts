import { expect, it } from "vitest";
import * as components from "@/components";

it("exports every component", () => {
  expect(Object.keys(components)).toEqual(["Button", "Card"]);
});
