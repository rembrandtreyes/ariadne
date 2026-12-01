// Stroke icons (24px grid). Decorative: always paired with a text label.
const P = {
  galaxy: 'M12 12m-2 0a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M5 6.5a1.5 1.5 0 1 0 0 .01M19 5a1.5 1.5 0 1 0 0 .01M18 18.5a1.5 1.5 0 1 0 0 .01M6 18a1.5 1.5 0 1 0 0 .01M6.3 7.4l4.2 3.4M17.8 6.2l-4.3 4.4M13.6 13.4l3.4 4.1M10.5 13.3l-3.4 3.6',
  architecture: 'M4 4h7v5H4zM13 4h7v5h-7zM8.5 15h7v5h-7zM7.5 9v2.5c0 1.5 1 2 2.5 2h4c1.5 0 2.5-.5 2.5-2V9M12 13.5V15',
  hotspots: 'M4 4h9v9H4zM15 4h5v5h-5zM15 11h5v9h-5zM4 15h9v5H4z',
  search: 'M11 4.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM20 20l-4.2-4.2',
  close: 'M6 6l12 12M18 6L6 18',
  sun: 'M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4',
  moon: 'M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z',
  ripple: 'M12 10a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM12 6.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11zM12 2.5a9.5 9.5 0 1 0 0 19 9.5 9.5 0 0 0 0-19z',
} as const;
export type IconName = keyof typeof P;
export function Icon({ name, size = 18 }: { name: IconName; size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.7} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={P[name]} />
    </svg>
  );
}
export function Mark() {
  return (
    <svg width="28" height="28" viewBox="0 0 28 28" aria-hidden="true">
      <rect x="2.5" y="2.5" width="23" height="23" rx="6" fill="none" stroke="currentColor" strokeWidth="1.7" strokeDasharray="76 8" strokeDashoffset="-4" />
      <rect x="8" y="8" width="12" height="12" rx="3" fill="none" stroke="currentColor" strokeWidth="1.7" strokeDasharray="38 7" strokeDashoffset="-27" />
      <path d="M14 .5v5h-3.5v6H14" fill="none" stroke="var(--thread)" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" />
      <circle cx="14" cy="14" r="2.3" fill="var(--thread)" />
    </svg>
  );
}
