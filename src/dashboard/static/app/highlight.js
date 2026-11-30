// Tokenizing syntax highlighter. It returns vnodes (never HTML strings), so source text can't inject markup,
// and every character of the input appears exactly once in the output.
import { html } from './lib.js';

const KW = {
  rust: 'as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while',
  js: 'abstract as async await break case catch class const continue debugger default delete do else enum export extends false finally for from function get if implements import in instanceof interface let new null of private protected public readonly return set static super switch this throw true try type typeof undefined var void while yield',
  python: 'and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return self True try while with yield',
  go: 'break case chan const continue default defer else fallthrough false for func go goto if import interface iota map nil package range return select struct switch true type var',
  java: 'abstract assert boolean break byte case catch char class const continue default do double else enum extends false final finally float for if implements import instanceof int interface long native new null package private protected public return short static super switch synchronized this throw throws true try var void volatile while',
  csharp: 'abstract as async await base bool break case catch class const continue decimal default delegate do double else enum event explicit false finally float for foreach if implicit in int interface internal is lock long namespace new null object out override params private protected public readonly ref return sealed short static string struct switch this throw true try typeof using var virtual void while',
  ruby: 'alias and begin break case class def defined? do else elsif end ensure false for if in module next nil not or redo rescue retry return self super then true undef unless until when while yield',
  php: 'abstract and array as break case catch class clone const continue declare default do echo else elseif empty extends false final finally fn for foreach function global if implements include instanceof interface isset list match namespace new null or private protected public require return static switch this throw trait true try unset use var while yield',
};
const KWS = Object.fromEntries(Object.entries(KW).map(([k, v]) => [k, new Set(v.split(' '))]));

// Groups: 1 comment, 2 string, 3 lifetime/char (rust), 4 number, 5 identifier, 6 anything else.
const NEVER = '(\\b\\B)';
const NUM = '(\\b\\d[\\d_]*(?:\\.\\d+)?(?:[eE][+-]?\\d+)?\\b|\\b0x[0-9a-fA-F_]+\\b)';
const RE = {
  rust: new RegExp(`(\\/\\/.*)|("(?:[^"\\\\]|\\\\.)*"?)|('(?:[^'\\\\]|\\\\.)'|'[A-Za-z_]\\w*)|${NUM}|([A-Za-z_]\\w*!?)|(\\s+|.)`, 'g'),
  js: new RegExp(`(\\/\\/.*)|("(?:[^"\\\\]|\\\\.)*"?|'(?:[^'\\\\]|\\\\.)*'?|\`[^\`]*\`?)|${NEVER}|${NUM}|([A-Za-z_$][\\w$]*)|(\\s+|.)`, 'g'),
  python: new RegExp(`(#.*)|("(?:[^"\\\\]|\\\\.)*"?|'(?:[^'\\\\]|\\\\.)*'?)|${NEVER}|${NUM}|([A-Za-z_]\\w*)|(\\s+|.)`, 'g'),
  ruby: new RegExp(`(#.*)|("(?:[^"\\\\]|\\\\.)*"?|'(?:[^'\\\\]|\\\\.)*'?)|(:[A-Za-z_]\\w*)|${NUM}|([A-Za-z_]\\w*[?!]?)|(\\s+|.)`, 'g'),
  php: new RegExp(`(\\/\\/.*|#.*)|("(?:[^"\\\\]|\\\\.)*"?|'(?:[^'\\\\]|\\\\.)*'?)|(\\$[A-Za-z_]\\w*)|${NUM}|([A-Za-z_]\\w*)|(\\s+|.)`, 'g'),
};
RE.go = RE.js; RE.java = RE.js; RE.csharp = RE.js;

/** Highlight one line. Returns an array of strings and <span> vnodes. */
export function highlightLine(line, lang) {
  const re = RE[lang] || RE.js;
  const kw = KWS[lang] || KWS.js;
  re.lastIndex = 0;
  const out = [];
  let m;
  let plain = '';
  const flush = () => { if (plain) { out.push(plain); plain = ''; } };
  while ((m = re.exec(line)) !== null) {
    const t = m[0];
    if (!t) { re.lastIndex++; continue; }
    let cls = '';
    if (m[1]) cls = 't-com';
    else if (m[2]) cls = 't-str';
    else if (m[3]) cls = 't-life';
    else if (m[4]) cls = 't-num';
    else if (m[5]) {
      if (kw.has(t)) cls = 't-kw';
      else if (/^[A-Z]/.test(t)) cls = 't-type';
      else if (line[re.lastIndex] === '(' || t.endsWith('!')) cls = 't-fn';
    }
    if (cls) { flush(); out.push(html`<span class=${cls}>${t}</span>`); } else plain += t;
  }
  flush();
  return out;
}
