# 2. The engine keeps its own registrations

2026-12-06.

## Context

In PHP, `wpb/string-blade-compiler` replaces the application's view factory, so a string
template shares the application's view finder, shared data and compiler. In Laravel for Rust
0.2, an engine receives a template only after the framework resolved a view file; a package
cannot hand the application's `BladeEngine` an in-memory source. That gap is recorded as a
draft for the framework maintainers (`upstream-drafts/rust-framework-in-memory-view-source.md`
in the garden's notes).

## Decision

`StringBlade` is its own oxblade `Environment`. The application registers helpers, directives,
conditions and components on it, and passes the loader that resolves includes. The Laravel
provider builds one over `resources/views`.

## Consequences

- A string template sees what was registered on the string engine, not what the application
  registered on its file views. PHP's string compiler is a separate instance too; its option to
  copy the file compiler's directives throws at boot on Laravel 13.45.
- When the framework can render an in-memory view source through the application's engine, a
  later release can offer that path. It is additive.
