import { render } from "@testing-library/react";
import { it } from "vitest";
import { Card } from "@/components";

it("shows a card", () => {
  render(<Card title="Plans" />);
});
