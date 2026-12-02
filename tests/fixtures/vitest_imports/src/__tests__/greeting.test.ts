import { expect, it, vi } from "vitest";
import { greeting } from "@/lib/greeting";

vi.mock("@/lib/flags", () => ({ enabled: () => true }));

it("greets beta users", () => {
  expect(greeting()).toBe("Hi (beta)");
});
