const VARIANTS = { primary: "btn-primary", danger: "btn-danger" };

export function Button({ variant = "primary" }: { variant?: "primary" | "danger" }) {
  return <button className={VARIANTS[variant]}>OK</button>;
}
