import { expect, it } from "vitest";

it("loads the flags when asked", async () => {
  const flags = await import("../lib/flags");
  expect(flags).toBeDefined();
});
