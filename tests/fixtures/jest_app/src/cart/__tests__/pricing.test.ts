// jest's globals: `describe`, `test` and `it` are not imported.
import { applyDiscount, roundCents } from "@/cart/pricing";
import { Cart } from "@/cart/cart";

jest.mock("@/cart/pricing", () => ({
  ...jest.requireActual("@/cart/pricing"),
}));

/** A helper of the test file: tests reach `Cart.add` through it. */
function cartOf(...prices: number[]): Cart {
  const cart = new Cart();
  for (const price of prices) {
    cart.add({ name: "item", price });
  }
  return cart;
}

describe("pricing", () => {
  test("applies a discount", () => {
    expect(applyDiscount(200, 10)).toBe(180);
  });

  describe.each([
    [1, 2, 3],
    [0.1, 0.2, 0.3],
  ])("a cart of %d and %d", (a, b, expected) => {
    it("totals to %d", () => {
      expect(cartOf(a, b).total()).toBe(expected);
    });
  });

  test.skip("rounds half up", () => {
    expect(roundCents(1.005)).toBe(1.01);
  });

  test.todo("formats prices");
});
