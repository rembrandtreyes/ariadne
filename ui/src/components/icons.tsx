// Stroke icons on a 24px grid. Decorative: always paired with a visible or screen-reader label.
const P = {
  map: 'M4 5h6v6H4zM14 5h6v4h-6zM14 13h6v6h-6zM4 15h6v4H4z',
  trace: 'M5 12h3M16 12h3M8 12a4 4 0 1 0 8 0a4 4 0 1 0 -8 0M3 6l2 6l-2 6M21 6l-2 6l2 6',
  search: 'M11 4.5a6.5 6.5 0 1 0 0 13a6.5 6.5 0 0 0 0 -13zM20 20l-4.2 -4.2',
  close: 'M6 6l12 12M18 6L6 18',
  sun: 'M12 8a4 4 0 1 0 0 8a4 4 0 0 0 0 -8zM12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4 -1.4M17.7 6.3l1.4 -1.4',
  moon: 'M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z',
  back: 'M15 6l-6 6l6 6',
  arrow: 'M5 12h14M13 6l6 6l-6 6',
  copy: 'M9 9h10v10H9zM5 15V5h10',
  editor: 'M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1 -1 1H5a1 1 0 0 1 -1 -1V7a1 1 0 0 1 1 -1h5',
  file: 'M7 3h7l5 5v13H7zM14 3v5h5',
  module: 'M4 7l8 -4l8 4v10l-8 4l-8 -4zM4 7l8 4l8 -4M12 11v10',
  fn: 'M10 20c2 0 2.5 -1.5 3 -4l2 -9c.5 -2.5 1 -4 3 -4M8 10h8',
  check: 'M5 12.5l4.5 4.5L19 7.5',
  test: 'M9 3h6M10 3v6l-5 9a2 2 0 0 0 1.8 3h10.4a2 2 0 0 0 1.8 -3l-5 -9V3M7.5 14h9',
} as const;
export type IconName = keyof typeof P;
export function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={P[name]} />
    </svg>
  );
}
/** Ariadne's mark: a labyrinth with the thread running out of it. */
export function Mark() {
  return (
    <svg width="22" height="22" viewBox="0 0 28 28" aria-hidden="true">
      <rect x="2.5" y="2.5" width="23" height="23" rx="6" fill="none" stroke="currentColor" strokeWidth="2" strokeDasharray="76 8" strokeDashoffset="-4" />
      <rect x="8" y="8" width="12" height="12" rx="3" fill="none" stroke="currentColor" strokeWidth="2" strokeDasharray="38 7" strokeDashoffset="-27" />
      <path d="M14 .5v5h-3.5v6H14" fill="none" stroke="var(--thread)" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" />
      <circle cx="14" cy="14" r="2.4" fill="var(--thread)" />
    </svg>
  );
}
