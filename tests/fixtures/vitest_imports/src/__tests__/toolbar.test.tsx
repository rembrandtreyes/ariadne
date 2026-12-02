import { render } from "@testing-library/react";
import { it } from "vitest";
import { Button } from "@/components";

it("shows a danger button", () => {
  render(<Button variant="danger" />);
});
