import { expect, it } from "vitest";
import type { Plan } from "@/lib/plans";

it("names a plan", () => {
  const plan: Plan = "free";
  expect(plan).toBe("free");
});
