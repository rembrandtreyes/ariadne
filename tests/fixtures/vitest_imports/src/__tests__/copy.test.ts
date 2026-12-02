import { expect, it } from "vitest";
import en from "@/locales/en.json";

it("greets in English", () => {
  expect(en.greeting).toBe("Hi");
});
