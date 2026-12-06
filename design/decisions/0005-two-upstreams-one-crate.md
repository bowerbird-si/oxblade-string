# 5. One crate for two PHP packages

2026-12-06.

## Context

`wpb/string-blade-compiler` renders a Blade template held in a string.
`flynsarmy/db-blade-compiler` renders one held in a model field. Both are small and do the same
thing from a different source; the second is installed with about as many downloads as the
first. The kit's parity contract takes one upstream per port.

## Decision

One crate, `oxblade-string`, ports both:

- `StringTemplate` and `StringBlade::render` follow `wpb/string-blade-compiler`.
- `DbTemplate`, `DbOptions` and `StringBlade::render_db` follow `flynsarmy/db-blade-compiler`.
- `wpb/string-blade-compiler` is the primary upstream in `parity.toml` and owns the fixtures.
  Every ability row of the second package names it in `upstream`, and its licence declaration is
  in NOTICE.

## Consequences

- One engine, one cache and one set of limits serve both. A database template is a string
  template with a key derived from the model.
- The second package declares MIT in `composer.json` and its README and ships no licence file;
  NOTICE says so instead of quoting a text that does not exist.
- The fixtures cover both packages in one Composer project, so one regeneration checks both.
