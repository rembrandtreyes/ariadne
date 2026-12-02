import { describe, expect, it } from "vitest";
import { price } from "@/price";

describe("price", () => {
  it("formats 0 cents", () => {
    expect(price(0)).toBe("$0.00");
  });
  it("formats 1 cents", () => {
    expect(price(1)).toBe("$0.01");
  });
  it("formats 5 cents", () => {
    expect(price(5)).toBe("$0.05");
  });
  it("formats 10 cents", () => {
    expect(price(10)).toBe("$0.10");
  });
  it("formats 99 cents", () => {
    expect(price(99)).toBe("$0.99");
  });
  it("formats 100 cents", () => {
    expect(price(100)).toBe("$1.00");
  });
  it("formats 101 cents", () => {
    expect(price(101)).toBe("$1.01");
  });
  it("formats 250 cents", () => {
    expect(price(250)).toBe("$2.50");
  });
  it("formats 999 cents", () => {
    expect(price(999)).toBe("$9.99");
  });
  it("formats 1000 cents", () => {
    expect(price(1000)).toBe("$10.00");
  });
  it("formats 12345 cents", () => {
    expect(price(12345)).toBe("$123.45");
  });
  it("formats 100000 cents", () => {
    expect(price(100000)).toBe("$1000.00");
  });
});
