# 4. The root template arrives through the loader

2026-12-06.

## Context

oxblade renders a view by name: it asks the loader for a source, compiles it through the
loader's `compile_with_config` hook, and runs the program. A string template has no name and no
file. The engine offers `render_str`, but it gives the view a fixed name and no request facts,
and it keeps no reusable program beyond the last string.

## Decision

- The engine's loader wraps the application's. For the name `<string>` it returns the template
  of the current render, once; every other name goes to the application's loader.
- The current render's template is held in a thread-local record for the duration of the
  render, so threads and nested renders (a helper that renders another template) each keep
  their own.
- The engine compiles the template once with `Environment::compile_source`, keeps the program
  in the cache, and hands that program back through the loader's hook when the engine asks.
- The view is named `<string>` in diagnostics: `undefined variable \`name\` at <string>:1:5`.

## Consequences

- Includes and layouts resolve through the application's loader, as PHP's string view uses the
  application's finder.
- A template cannot include `<string>` to recurse into itself: the root is served once per
  render, and the engine's depth limit holds anyway.
- The name `<string>` is part of the crate's error messages.
