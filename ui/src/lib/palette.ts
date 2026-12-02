// Module colours: the colour story of every graph view. Hues are spread around the wheel and tuned for
// similar perceived lightness, so no module shouts louder than another; biggest modules get the most
// distinct hues. Risk (amber/red), tests (green) and selection (violet) sit outside this set.
const DARK = ['#7C8CFF', '#F0A64A', '#4CC9A4', '#F06B86', '#B98CF5', '#4FB8EC', '#E3CF55', '#93D46A', '#F28FC6', '#86A8BC', '#E0905F', '#5DD3CB', '#C9A8FF', '#A8C45C', '#FF9F8C', '#A3AEBA'];
const LIGHT = ['#4255E0', '#C7781A', '#13936F', '#CC3C5B', '#8452C9', '#1F86BF', '#A68F06', '#4E9A2A', '#C2508D', '#53768A', '#B35E2C', '#16968F', '#9168D9', '#6E8A23', '#D45E4A', '#6B7682'];

export function modulePalette(modules: { name: string; size: number }[], dark: boolean): Map<string, string> {
  const pal = dark ? DARK : LIGHT;
  const sorted = [...modules].sort((a, b) => b.size - a.size || a.name.localeCompare(b.name));
  return new Map(sorted.map((m, i) => [m.name, pal[i % pal.length] as string]));
}
