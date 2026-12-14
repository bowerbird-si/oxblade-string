# 6. A restricted engine on oxblade's policy

2026-12-10.

## Context

Decision 1 deferred a mode for untrusted templates until the engine owned the boundary. oxblade
0.4 shipped it: `RestrictedPolicy::v1`, `RestrictedEnvironment::check_str` and
`RestrictedEnvironment::render_str`, a sealed policy that admits a template before anything
runs and evaluates it over a JSON object with no registrations, loader or request.

## Decision

- The crate adds `RestrictedBlade`, a thin wrapper over that environment: `render_str`,
  `render`, `render_db`, `render_db_field` and `check_str`.
- The crate adds nothing to the policy: no registrations, no loader, no extra allow-list, and
  no changes to the policy's render ceilings. Since 0.3.0, a restricted engine keeps eight
  source-keyed environments under its own fixed policy. See the [threat model](../threat-model.md).
- `StringBlade` keeps its contract: a template on it is code, and the crate says so wherever
  the two engines are introduced.
- The language and the refusals are documented from what the engine does, with tests for each
  construct the documentation lists and for a refusal of each family it names.

## Consequences

- A template from an author the application does not trust can be rendered without running
  code. Its literal text is still markup: the output is not sanitized.
- The policy is versioned in the engine. A v2 changes what the restricted language accepts;
  the crate's tests then say which constructs changed.
- The fuzz target `restricted` checks the property the documentation promises: a value of the
  data never reaches the output as markup.
