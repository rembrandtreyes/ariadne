import { describe, expect, it } from "vitest";
import { slugify } from "../strings";
import { format } from "../lib";

describe("strings", () => {
  it("slugifies", () => {
    expect(slugify("Hello World")).toBe("hello-world");
  });

  it("title-cases", () => {
    expect(format.titleCase("hello world")).toBe("Hello World");
  });
});
