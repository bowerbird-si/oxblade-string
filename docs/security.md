# Security

Decide which templates you may render, and what stops a template or its data from costing too
much or printing markup you did not intend.

## A template is code

Both PHP packages compile a template and run it. A template decides what is printed and calls
every helper, directive, condition and component registered on its engine. It can include every
view the loader finds.

- Render only templates you trust, as you would run only code you trust.
- Content written by untrusted authors is **not supported** by this release. A restricted mode
  for such content needs a policy in the engine itself; oxblade plans one for 0.4
  ([bowerbird-si/oxblade#78](https://github.com/bowerbird-si/oxblade/issues/78)), and a later
  release of this crate will build on it.
- Templates stored in a database are code. Review them like code, and keep write access to them
  to the people who may deploy code.

What a template cannot do here, where PHP could:

- Run PHP. `@php` and `<?php` are compile errors in oxblade.
- Write files. PHP writes compiled templates to disk; this crate holds them in memory.
- Call anything the application did not register on this engine. It does not inherit the
  application's other services.
- Print a raw `@dump` or exit through `@dd` unless the application turns debug directives on.

## Data values

`{{ value }}` escapes HTML, including existing entities, as PHP's `e()` does. Three ways print
markup, and each is the application's decision:

| Call | Prints markup when |
| --- | --- |
| `{{ value }}` | The field was declared with `render_with_markup`. |
| `{!! field !!}` | The field was declared with `render_with_markup`. On plain data it is a render error. |
| `@json(value)`, `@js(value)` | Always, as encoded JSON or JavaScript. |

In PHP a raw echo prints any string. Here plain JSON data is never printed raw: declare the
field with `render_with_markup`, and sanitize the value first when it comes from someone you do
not trust.

## Request facts

PHP helpers read the request themselves: `@csrf`, `@error`, `@env`, `session()`. Here a template
sees request facts only when the application passes them with `render_with_request`: the
session, the validation errors, the user and the environment name. Without them, `@csrf` fails
for lack of a session token.

Pass only what the template may see.

## Limits

PHP has no limits. Every render is bounded:

| Bound | Default | Set with |
| --- | --- | --- |
| Template source | 256 KiB | `Limits::with_template_bytes` |
| Data, as JSON | 256 KiB | `Limits::with_data_bytes` |
| Data nesting | 64 levels | fixed |
| Output of a render | 1 MiB | `Limits::with_output_bytes` |
| Loop iterations of a render | 20 000 | `Limits::with_iterations` |
| Items in a collection | 100 000 | `Limits::with_expansion` |
| Depth of nested views | 64 | `Limits::with_depth` |
| Evaluation work | 2^27 work units | `Limits::with_work` |

The first three are checked before the template is parsed. A limit is an `ErrorKind::Limit`.

The work limit matters most for time. A loop can compare large values on every iteration, and
oxblade's work meter does not weigh a comparison by the length of its operands
([bowerbird-si/oxblade#113](https://github.com/bowerbird-si/oxblade/issues/113)). Plain oxblade
leaves work unlimited in the 0.3 line. This crate always sets the limit. Measured in a release
build:

| Loop of 100 000 iterations comparing a 1 MiB string | Time |
| --- | --- |
| No work limit | 383 seconds |
| oxblade's `RECOMMENDED_WORK_LIMIT`, 2^30 | 4.2 seconds |
| This crate's default, 2^27 | 0.6 seconds |

A listing page of 1000 items with a nested loop passes with more than eight times the default
budget. Each application decides how much worst-case CPU a render may cost: lower the work limit
or the data limit to tighten it, and raise them for larger pages knowing this.

Compiles run one at a time per engine, and the compiled-template cache is bounded, so memory
does not grow with the number of distinct templates rendered. [Caching](caching.md) has its size.

## What is not covered

- Making a hostile author's output safe for other users' browsers. A template's own markup is
  emitted as written; sanitize or isolate that output elsewhere.
- The helpers, directives and components the application registers. They are code that handles
  untrusted data; review them like any other.
- The view files behind the loader.

The full model, with the measurements and the fuzz targets, is in `design/threat-model.md` in
the repository.
