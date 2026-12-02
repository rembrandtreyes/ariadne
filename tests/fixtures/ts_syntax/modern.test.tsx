// TSX that compiles and that the grammar once read with errors, beside the
// generic arrow functions TSX allows.
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import styled from "styled-components";
import { Button, type ButtonProps } from "./Button";

vi.mock("./theme", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./theme")>()),
  dark: true,
}));

const first = <T,>(items: T[]): T | undefined => items[0];
const keyed = <T extends { id: string }>(items: T[]) => items.map((i) => i.id);
const Frame = styled.div<{ $wide: boolean }>`
  width: ${({ $wide }) => ($wide ? "100%" : "auto")};
`;
const props = { label: "Save" } satisfies ButtonProps;

// An `&` in JSX text that starts no character reference is text.
const Terms = () => (
  <section>
    <h3>Terms & Conditions</h3>
    <p>
      <strong>Save & Exit</strong> keeps the draft & its attachments, R&amp;D included.
    </p>
  </section>
);

// A type of a module named in an annotation, with type arguments.
type TableProps = {
  columns?: import("./Button").ButtonProps<string>[];
  render: (row: import("./Button").ButtonProps) => void;
};

class Store {
  static accessor count = 0;
}

describe("<Button />", () => {
  it("renders its label", () => {
    render(
      <Frame $wide>
        <a href="https://example.com/?utm_source=app&utm_medium=email&amp;x=1">Home</a>
        <Button {...props} onClick={() => first<number>([Store.count])} />
      </Frame>,
    );
    expect(screen.getByText("Save")).toBeTruthy();
    expect(keyed([{ id: "a" }])).toEqual(["a"]);
  });
});
