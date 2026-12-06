# Threat model

Who can make this package do something bad, and what stops them. Read it with the crate
docs (`src/lib.rs`) and `decisions/0001-trusted-templates-only.md`.

## What the package does

It hands a Blade template to the oxblade engine and returns the HTML. A template is a string
(`StringTemplate`) or a model field (`DbTemplate`). The engine is an oxblade `Environment`
with its own registrations, over a loader the application chooses.

## Assets

- The server: its files, secrets, database and anything reachable from Rust code the template
  can call.
- The application's data: what a template can read, and what it prints.
- Availability: CPU, memory and time of the process.

## Trust boundaries

| Input | Trust | Why |
| --- | --- | --- |
| The template source | **Trusted. It is code.** | As in PHP: it decides what runs and what is printed. oxblade expressions are narrower than PHP (no `eval`, no filesystem), but a template calls every helper registered on the engine and includes every view the loader finds. |
| View data | Untrusted values | `{{ }}` escapes them. A field is printed as markup only when the application declares it with `render_with_markup`, or by a raw echo. |
| Views behind the loader | The application's | Files under `resources/views`, or whatever loader the application passes. |
| A model field | Trusted. It is a template. | Same as a template source. |
| The PHP fixtures | Data only | JSON written by the oracle; read by tests. |

## Attackers and controls

### 1. Someone who controls a data value

Goal: markup injection (cross-site scripting) through a value a template prints.

- `{{ value }}` escapes HTML, including existing entities (double encoding, as PHP's `e()`).
- A raw echo (`{!! value !!}`) of plain JSON data is a **render error**. PHP prints any string
  raw; here raw output needs a field the application declared markup in the same call.
- `render_with_markup` prints the declared field as it is, also through `{{ }}`. The
  application sanitizes it first when its origin is not trusted.
- Data is JSON only. It cannot carry a callable or an object with methods into the template.

### 2. Someone who controls the template

**Out of scope for 0.1, and documented as such**: a template is code, as in both PHP packages.
Render only templates you trust. Content from untrusted authors is not supported until oxblade
ships its restricted policy ([bowerbird-si/oxblade#78](https://github.com/bowerbird-si/oxblade/issues/78));
a later release of this crate builds a restricted engine on it.

What limits such an author anyway:

- No PHP. `@php` and `<?php` are compile errors in oxblade.
- No files are written. PHP's packages write compiled files to `storage/framework/views` and
  `storage/app/db-blade-compiler/views`; a template cannot name or reach a path here.
- Only what the application registered is callable: helpers, directives, conditions and
  components on this engine, plus oxblade's built-ins. The engine does not inherit the
  application's other services.
- Includes and layouts resolve through the loader and nothing else.
- `@dump` and `@dd` do nothing unless the application turns debug directives on.

### 3. Someone who can make the application render a large or hostile input

Goal: denial of service. Every render is bounded before and during execution:

| Bound | Default | Checked |
| --- | --- | --- |
| Template source | 256 KiB | Before anything is parsed (`ErrorKind::Limit`). |
| Data, as JSON | 256 KiB | Before parsing, with a writer that stops at the limit instead of copying the data. |
| Data nesting | 64 levels | Before parsing. |
| Output | 1 MiB | By the engine, per render. |
| Loop iterations | 20 000 | By the engine. |
| Collection size | 100 000 | By the engine. |
| View depth | 64 | By the engine. |
| Evaluation work | 2^27 work units | By the engine's work meter. The crate always sets the limit; plain oxblade leaves work unlimited in 0.3.x. |

- Compiles are serialized: one at a time per engine, so concurrent renders cannot multiply
  compile work.
- The compiled-template cache holds at most 256 entries and 8 MiB of template source, least
  recently used first. The engine keeps one further entry. Memory does not grow with the number
  of distinct templates rendered.
- The root template is served once per render; a template cannot include the engine's own
  root name to recurse into itself beyond the depth limit.
- A model field that is missing is an error, not an empty render.

The limits are a documented difference from PHP, which has none.

The work limit is the one that bounds a loop comparing large values, because the engine does
not weigh a comparison by the length of its operands
([bowerbird-si/oxblade#113](https://github.com/bowerbird-si/oxblade/issues/113)). Measured in a
release build: a loop of 100 000 iterations comparing a 1 MiB string takes 383 seconds with no
work limit, 4.2 seconds with oxblade's `RECOMMENDED_WORK_LIMIT` (2^30), and 0.6 seconds with
this crate's 2^27. A listing page of 1000 items with a nested loop passes with more than eight
times the default budget. Each application decides whether half a second of worst-case CPU per
render is acceptable; `Limits::with_work` and `Limits::with_data_bytes` lower it further.

## The cache

- One entry per cache key, as PHP keeps one file. An entry is reused only when the SHA-256 of
  the template equals the entry's. PHP serves the old template under a reused key until it
  expires; this crate never does.
- Keys derived from PHP's recipes use MD5, to reproduce PHP's strings. MD5 is not used for
  anything that needs a secure hash; a collision cannot make the engine render another
  template, because the content digest is checked.
- The clock is injectable so the age rules are tested at their boundaries; whole seconds, as PHP.

## Dependencies

- `oxblade` 0.3: the engine. Its own limits and threat model apply.
- `md-5` and `sha2` (RustCrypto): key strings and the content digest.
- `laravel-rust` 0.2, optional, for the service provider.
- Advisories are checked by `cargo-deny` in `scripts/kit ci` and in the kit's daily run.

## Fuzz targets

`fuzz/` holds one target per parser of untrusted-shaped input, with a committed corpus:

| Target | Input | Invariants |
| --- | --- | --- |
| `render` | Arbitrary template and JSON data | No panic. Output is at most the output limit. A failure is one of the crate's errors. |
| `limits` | Templates built by nesting, repetition, loops and long chains; data nested deeply or padded | No panic and no hang. Oversized templates are `TemplateBytes`; oversized or deep data is `DataBytes` or `DataDepth`. |
| `cache_keys` | Arbitrary table, field, id and template | Keys are 32 hex characters or the key given; the same input gives the same key. |

Run them with the commands in `fuzz/README.md`.

## What this model does not cover

- Making a hostile author's output safe for other users' browsers. A template's own markup is
  emitted as written. Sanitize or isolate that output elsewhere.
- The application's helpers, directives and components. They are code the template can call;
  review them like any code that handles untrusted data.
- The view files behind the loader.
