import { roundCents } from "./pricing";

export interface Line {
  name: string;
  price: number;
}

export class Cart {
  private lines: Line[] = [];

  add(line: Line): void {
    this.lines.push(line);
  }

  total(): number {
    return roundCents(this.lines.reduce((sum, line) => sum + line.price, 0));
  }
}
