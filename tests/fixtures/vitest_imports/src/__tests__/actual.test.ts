import { expect, it, vi } from "vitest";

it("keeps the real flags", async () => {
  const real = await vi.importActual<object>("@/lib/flags");
  expect(real).toBeDefined();
});
