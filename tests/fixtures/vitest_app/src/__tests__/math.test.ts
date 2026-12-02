import { describe, expect, it, vi } from "vitest";
import { add, multiply } from "@/lib/math";

vi.mock("@/lib/logger", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/math")>();
  return { ...actual };
});

/** A helper of the test file: tests reach `multiply` through it. */
function square(n: number): number {
  return multiply(n, n);
}

describe("math", () => {
  it("adds two numbers", () => {
    expect(add(1, 2)).toBe(3);
  });

  it.each([
    [2, 4],
    [3, 9],
  ])("squares %i", (n, expected) => {
    expect(square(n)).toBe(expected);
  });

  it.todo("divides");
});
