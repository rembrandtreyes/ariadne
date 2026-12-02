import { enabled } from "./flags";

export function greeting(): string {
  return enabled("beta") ? "Hi (beta)" : "Hi";
}
