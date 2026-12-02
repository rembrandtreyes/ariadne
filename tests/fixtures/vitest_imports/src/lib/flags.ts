const DEFAULTS = { beta: false };

export function enabled(name: "beta"): boolean {
  return DEFAULTS[name];
}
