// Rendering primitives. htm templates compile to Preact vnodes: every interpolated value
// becomes a text node or a DOM property, never parsed HTML, so data from the index cannot inject markup.
import { h, render, Fragment, createContext } from '../vendor/preact.mjs';
import {
  useState, useEffect, useLayoutEffect, useRef, useMemo, useCallback, useContext, useReducer, useId,
} from '../vendor/hooks.mjs';
import htm from '../vendor/htm.mjs';

export const html = htm.bind(h);
export {
  h, render, Fragment, createContext,
  useState, useEffect, useLayoutEffect, useRef, useMemo, useCallback, useContext, useReducer, useId,
};

/** Observe an element's size. Returns [ref, {width, height}]. */
export function useSize() {
  const ref = useRef(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return undefined;
    const update = () => {
      const r = el.getBoundingClientRect();
      setSize(s => (Math.abs(s.width - r.width) < 0.5 && Math.abs(s.height - r.height) < 0.5 ? s : { width: r.width, height: r.height }));
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, size];
}

/** Close something when the user clicks outside `refs` or presses Escape. */
export function useDismiss(open, onClose, refs) {
  // Layout effect: listeners must exist before the popover is visible, or a fast Escape is lost.
  useLayoutEffect(() => {
    if (!open) return undefined;
    const onDown = e => {
      if (refs.some(r => r.current && r.current.contains(e.target))) return;
      onClose();
    };
    const onKey = e => { if (e.key === 'Escape') { e.stopPropagation(); onClose(true); } };
    const onScroll = e => { if (!refs.some(r => r.current && r.current.contains(e.target))) onClose(); };
    document.addEventListener('pointerdown', onDown, true);
    document.addEventListener('keydown', onKey, true);
    document.addEventListener('scroll', onScroll, true);
    return () => {
      document.removeEventListener('pointerdown', onDown, true);
      document.removeEventListener('keydown', onKey, true);
      document.removeEventListener('scroll', onScroll, true);
    };
  }, [open]);
}

/** Position a fixed popover next to an anchor, kept inside the viewport. */
export function placePopover(anchor, pop, { align = 'start', gap = 6 } = {}) {
  if (!anchor || !pop) return;
  const a = anchor.getBoundingClientRect();
  const p = pop.getBoundingClientRect();
  const vw = window.innerWidth, vh = window.innerHeight, m = 12;
  let left = align === 'end' ? a.right - p.width : a.left;
  left = Math.max(m, Math.min(left, vw - p.width - m));
  let top = a.bottom + gap;
  if (top + p.height > vh - m && a.top - gap - p.height > m) top = a.top - gap - p.height;
  top = Math.max(m, Math.min(top, vh - p.height - m));
  pop.style.left = `${Math.round(left)}px`;
  pop.style.top = `${Math.round(top)}px`;
}
