import { describe, expect, it } from "vitest";
import { format } from "./format";

describe("format", () => {
  it("puts the symbol first", () => {
    expect(format(3)).toBe("$3");
  });
});
