// Tokenizing syntax highlighter returning React nodes: every character of the source appears exactly once,
// and nothing is ever parsed as HTML.
import type { ReactNode } from 'react';

const KW: Record<string, string> = {
  rust: 'as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while',
  js: 'async await break case catch class const continue default delete do else export extends false finally for function if import in instanceof let new null of return static super switch this throw true try typeof undefined var void while yield interface type',
  python: 'and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return self True try while with yield',
};
const KWS: Record<string, Set<string>> = Object.fromEntries(Object.entries(KW).map(([k, v]) => [k, new Set(v.split(' '))]));
const NUM = '(\\b\\d[\\d_]*(?:\\.\\d+)?\\b)';
const RE: Record<string, RegExp> = {
  rust: new RegExp(`(\\/\\/.*)|("(?:[^"\\\\]|\\\\.)*"?)|('(?:[^'\\\\]|\\\\.)'|'[A-Za-z_]\\w*)|${NUM}|([A-Za-z_]\\w*!?)|(\\s+|.)`, 'g'),
  js: new RegExp(`(\\/\\/.*)|("(?:[^"\\\\]|\\\\.)*"?|'(?:[^'\\\\]|\\\\.)*'?|\`[^\`]*\`?)|(\\b\\B)|${NUM}|([A-Za-z_$][\\w$]*)|(\\s+|.)`, 'g'),
  python: new RegExp(`(#.*)|("(?:[^"\\\\]|\\\\.)*"?|'(?:[^'\\\\]|\\\\.)*'?)|(\\b\\B)|${NUM}|([A-Za-z_]\\w*)|(\\s+|.)`, 'g'),
};

export function langOf(file: string): 'rust' | 'js' | 'python' {
  if (file.endsWith('.rs')) return 'rust';
  if (file.endsWith('.py')) return 'python';
  return 'js';
}

export function highlight(line: string, lang: 'rust' | 'js' | 'python'): ReactNode[] {
  const re = RE[lang] as RegExp;
  const kw = KWS[lang] as Set<string>;
  re.lastIndex = 0;
  const out: ReactNode[] = [];
  let plain = '', m: RegExpExecArray | null, k = 0;
  while ((m = re.exec(line)) !== null) {
    const t = m[0];
    if (!t) { re.lastIndex++; continue; }
    let cls = '';
    if (m[1]) cls = 'tc'; else if (m[2]) cls = 'ts'; else if (m[3]) cls = 'tl'; else if (m[4]) cls = 'tn';
    else if (m[5]) cls = kw.has(t) ? 'tk' : /^[A-Z]/.test(t) ? 'tt' : line[re.lastIndex] === '(' || t.endsWith('!') ? 'tf' : '';
    if (cls) { if (plain) { out.push(plain); plain = ''; } out.push(<span key={k++} className={cls}>{t}</span>); } else plain += t;
  }
  if (plain) out.push(plain);
  return out;
}
