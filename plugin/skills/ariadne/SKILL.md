---
name: ariadne
description: Answer questions about how code is connected from the Ariadne call graph. Use when asked who calls a function, what a change would break, which tests cover a function, how one function reaches another, or where something is defined.
---

# Ariadne

This repository has a call graph, served by the `ariadne` MCP tools. Every
call in it is resolved by type to the one definition it reaches. Ask it
first, before Grep or Read, when the question is about how code is
connected. One call returns the whole answer, with file and line for every
function.

| Question | Tool |
|---|---|
| Who calls this? What breaks if it changes? Which tests reach it? | `impact` |
| How does this function reach that one? What does it call? | `trace` |
| Where is this defined? What is in this file? | `explore` |
| Dead code, call cycles, hotspots, architecture rules | `audit` |

## Reading an answer

- `callers` are certain. Each has a `distance`: 1 calls the function, 2
  calls one of its callers, and so on. Keep the distances the question is
  about.
- `possible_callers` are calls by that name the index could not link by
  type. Each shows the `call` as written. Count the ones that call the
  target; when the name is defined once in the repository they almost
  always do.
- A step of a `trace` marked `possible` is such a call too: confirm it at
  its `call_line`.
- `candidates` means the name fits several definitions. Call again with
  the `file` (and `line`) of the one you mean.
- A `stale` block names files that changed after they were indexed. Read
  those files.
- `"indexing": true` means the index is being built for the first time.
  Ask again in a few seconds.

## When not to use it

String literals, comments and configuration are not in the graph: use
text search. To read an implementation in full, use Read; `explore`
returns the first 80 lines. Ariadne does not edit anything.

## If the tools are missing

The plugin starts `ariadne serve`, so the `ariadne` binary has to be on
`PATH`. Install it from https://github.com/rembrandtreyes/ariadne and
start a new session.
