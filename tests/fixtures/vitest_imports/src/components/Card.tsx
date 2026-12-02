const PADDING = 4;

export function Card({ title }: { title: string }) {
  return <section style={{ padding: PADDING }}>{title}</section>;
}
