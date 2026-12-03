// A hover card that says what something is and what clicking it does. It lives outside the views'
// render tree (a tiny external store), so moving the pointer over a map never re-renders the map.
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react';

export type CardContent = { title: string; lines?: string[]; action?: string; tone?: 'risk' | 'test' };
type State = (CardContent & { x: number; y: number }) | null;

let state: State = null;
const subs = new Set<() => void>();
const emit = () => subs.forEach(f => f());

export const hoverCard = {
  show(e: { clientX: number; clientY: number }, c: CardContent) { state = { ...c, x: e.clientX, y: e.clientY }; emit(); },
  move(e: { clientX: number; clientY: number }) { if (state) { state = { ...state, x: e.clientX, y: e.clientY }; emit(); } },
  hide() { if (state) { state = null; emit(); } },
};

/** Props that attach a card to an element. */
export function cardProps(c: CardContent) {
  return {
    onMouseEnter: (e: React.MouseEvent) => hoverCard.show(e, c),
    onMouseMove: (e: React.MouseEvent) => hoverCard.move(e),
    onMouseLeave: () => hoverCard.hide(),
  };
}

export function HoverCard() {
  const s = useSyncExternalStore(cb => { subs.add(cb); return () => subs.delete(cb); }, () => state);
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  // A click usually moves or replaces the element under the pointer (re-centring, opening a panel), and
  // then no mouseleave ever fires. Clear the card on any press, scroll or navigation.
  useEffect(() => {
    const hide = () => hoverCard.hide();
    const evs = ['pointerdown', 'wheel', 'keydown', 'hashchange', 'blur'] as const;
    evs.forEach(e => window.addEventListener(e, hide, true));
    return () => evs.forEach(e => window.removeEventListener(e, hide, true));
  }, []);
  useLayoutEffect(() => {
    if (!s || !ref.current) { setPos(null); return; }
    const r = ref.current.getBoundingClientRect();
    let left = s.x + 16, top = s.y + 18;
    if (left + r.width > window.innerWidth - 8) left = Math.max(8, s.x - r.width - 12);
    if (top + r.height > window.innerHeight - 8) top = Math.max(8, s.y - r.height - 12);
    setPos({ left, top });
  }, [s]);
  if (!s) return null;
  return (
    <div ref={ref} className="hovercard" aria-hidden="true" style={{ left: pos?.left ?? s.x + 16, top: pos?.top ?? s.y + 18, visibility: pos ? 'visible' : 'hidden' }}>
      <b className={s.tone ? `t-${s.tone}` : undefined}>{s.title}</b>
      {s.lines?.map((l, i) => <span key={i}>{l}</span>)}
      {s.action && <em>{s.action}</em>}
    </div>
  );
}
