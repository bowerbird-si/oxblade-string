# 1. Trusted templates only in the first release

2026-12-06.

## Context

A Blade template compiled from a database or a request is code execution in PHP. The plan for
this crate asked for a restricted mode that is safe by default for such content: no raw echoes,
no code blocks, no function calls unless allowed.

Two independent reviews of that plan found that a package cannot build that boundary on oxblade
0.3: the compiled program can be inspected only through doc-hidden types that may change in a
patch release, and a loader hook does not see every program the engine runs. oxblade's owner
decided the engine will own the boundary: a built-in restricted policy, designed in
[bowerbird-si/oxblade#78](https://github.com/bowerbird-si/oxblade/issues/78) and planned for 0.4.

## Decision

- 0.1 renders trusted templates only, as both PHP packages do. The README, the crate docs and
  the threat model say so in the first lines.
- The crate does not build a partial sandbox on hidden engine types.
- When oxblade ships its restricted policy, a later release of this crate adds a restricted
  engine on top of it.

## Consequences

- Untrusted template authors are not supported in 0.1. The limits and the cache still bound
  what a template can cost.
- The restricted engine can be added without breaking changes: it is a new type, and the
  existing engine keeps its contract.

## Update, 2026-12-10

oxblade 0.4 shipped the restricted policy. [Decision 6](0006-restricted-engine.md) adds the
restricted engine on it; the first two decisions above still hold for `StringBlade`.
