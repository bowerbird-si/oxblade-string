# 7. The loader owns the compile

2026-12-10. Amends decisions 3 and 4.

## Context

The first design compiled a string template before the render and handed the program to the
engine when the loader recognized the same source allocation. oxblade reaches a view's program
by three paths: the plain path, a path with source hooks or template directives, and one that
recompiles on every render for an unkeyed hook. Only the first asks the loader with the
template as it was given. On the others the engine compiled a second time, outside the
crate's lock, and the reuse rule did not apply.

## Decision

- A string template is compiled or reused in one place: the loader's `compile_with_config`,
  which every path the engine compiles by ends in. The crate no longer compiles ahead of a
  render.
- The entry's digest covers the template as it was given and as the engine prepared it.
- The program a render uses is taken under the cache's lock, with the digest and age checks
  that admit it. A render refreshes only the entry it rendered, by a generation number.
- `StringBlade::compiles` exposes the compile count, and the reuse rules are tested on the
  render path through it.

## Consequences

- Template directives and source hooks now follow the same reuse rule as plain templates,
  and the final compilation of a string template is serialized.
- oxblade keeps the program of the last template it rendered under a view name, and serves a
  byte-identical source from it without asking the loader. For an unchanged template rendered
  again, nothing compiles and the crate's rule is not consulted. The output is the same, since
  the program is. The documentation says so; the tests keep it apart from what the crate rules.
- Compile errors come from the engine's own path, with the line and column resolved.
- Nothing of the render in progress is held while the compiler runs: an echo-source transform
  may render on the same thread, on this engine or on another.
- Only that final compilation is serialized. Included views, and the steps before it (source
  hooks, lexing, directive expansion), are not; the documentation says so.
