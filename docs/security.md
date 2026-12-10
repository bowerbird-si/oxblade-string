# Security

Decide which engine a template needs, and what stops a template or its data from costing too
much or printing markup you did not intend.

## A template is code

`StringBlade` renders templates as both PHP packages do: it compiles the template and runs it.
A template decides what is printed and calls every helper, directive, condition and component
registered on its engine, and oxblade's built-ins. It includes every view the loader finds.

- Render only templates you trust, as you would run only code you trust.
- Templates stored in a database are code. Review them like code, and keep write access to them
  to the people who may deploy code.
- For a template from an author you do not trust, use `RestrictedBlade`.

What a template cannot do on `StringBlade`, where PHP could:

- Run PHP. `@php` and `<?php` are compile errors in oxblade.
- Write files. PHP writes compiled templates to disk; this crate holds them in memory.
- Call anything the application did not register on this engine. The engine does not inherit
  the application's other services.
- Print a raw `@dump` or stop through `@dd` unless the application turns oxblade's debug
  directives on with `extend`.

## Restricted mode

`RestrictedBlade::new()` gives an engine under oxblade's restricted policy. A template there is
not code: before anything runs, the policy admits it, and it refuses whatever the policy does
not list. Use it for templates its readers can write.

The language:

- Literal text, `@@`, `@verbatim … @endverbatim` and Blade comments.
- `{{ expr }}` and `{{{ expr }}}`, both HTML-escaped, including existing entities. The value
  must be a scalar or null.
- `@if … @elseif … @else … @endif` and `@unless … @endunless`.
- `@foreach (item in items) … @endforeach` and `@forelse (item in items) … @empty … @endforelse`,
  over a JSON array of the data.
- `@checked`, `@selected`, `@disabled`, `@readonly` and `@required`.
- Expressions of literals, fields of the data and loop items, `!`, `??`, `&&`, `||`, `==` and
  `!=`. A missing field is an error unless `??` follows it.

Everything else is refused with an error that names the line and column: raw `{!! … !!}`,
`@php`, `@let` and `@code`, every function and method call, `@include`, components, sections,
`@for` and `@while`, arithmetic. The engine has no registrations, no loader and no request.

The policy fixes its own ceilings: a template of at most 64 KiB, data of at most 4096 entries
(measured with a flat array), and finite budgets to prepare, compile and evaluate. This crate's
limits below do not apply to it. Measured in a release build, a three-deep loop over 4096 items
and a template at the size limit made of echoes were each stopped within 0.4 milliseconds.

What restricted mode does not do: sanitize markup. The template's own literal text is markup,
and its author chooses the context each echo sits in. Escape or isolate the output when hostile
authors write content that other users see.

## Data values

`{{ value }}` escapes HTML, including existing entities, as PHP's `e()` does. On `StringBlade`
four constructs print without escaping, and each needs the application's decision:

| Construct | Prints as it is when |
| --- | --- |
| `{!! field !!}` | The field was declared with `render_with_markup`. On plain data it is a render error. |
| `{{ field }}` | The field was declared with `render_with_markup`. |
| `@lang(key)`, `@choice(key, count, replacements)` | Always. A translation is printed as markup, as Laravel's directives do, and a missing translation is the key itself. |
| `@json(value)`, `@js(value)` | Always, as JSON or JavaScript: encoded, not HTML-escaped. |

In PHP a raw echo prints any string. Here plain JSON data is never printed raw by an echo:
declare the field with `render_with_markup`, and sanitize the value first when it comes from
someone you do not trust. Never pass data a user wrote as the key of `@lang` or `@choice`, or
in their replacements: write `{{ __(key) }}`, which escapes the result.

## Request facts

PHP helpers read the request themselves: `@csrf`, `@error`, `@env`, `session()`. A template
sees request facts only when the application passes them with `render_with_request`: the
session, the validation errors, the user and the environment name. Without them `@csrf` fails
for lack of a session token, and the environment is `production`.

The request is not measured against the data size limit. It holds the application's own values,
which the engine meters as work when it copies them. Pass only what the template may see.

## Limits

PHP has no limits. Every render on `StringBlade` is bounded:

| Bound | Default | Set with |
| --- | --- | --- |
| Template source | 256 KiB | `Limits::with_template_bytes` |
| Data, as JSON | 256 KiB | `Limits::with_data_bytes` |
| Data nesting | 64 levels | fixed |
| Entries in the data | 100 000 | `Limits::with_expansion` |
| Output of a render | 1 MiB | `Limits::with_output_bytes` |
| Loop iterations of a render | 20 000 | `Limits::with_iterations` |
| Depth of nested views | 64 | `Limits::with_depth` |
| Evaluation work | 2^27 work units | `Limits::with_work` |

The template size and the data depth and size are checked before anything is parsed or read
recursively. A limit is an `ErrorKind::Limit`. `with_work` refuses `usize::MAX`, which oxblade
reads as unlimited: a render here is always bounded.

The limits apply to the string template. Views it includes come from the loader and are the
application's.

## What a render can cost

The work limit is the one that bounds time. It counts the engine's operations, weighted by the
bytes they compare and copy. An eighth of oxblade's own default, it leaves room for a real page
and still stops a template built to burn work. Measured in a release build with the defaults:

| Template | Stopped by | CPU time |
| --- | --- | --- |
| Sort an array of 60 000 numbers in a loop | work | 3.1 to 3.4 seconds |
| Upper-case two 128 KiB strings and compare them, in a loop | work | 1.6 to 1.8 seconds |
| Replace inside a 128 KiB string, in a loop | work | 0.8 seconds |
| Compare two 128 KiB strings in a loop | work | 7 to 11 milliseconds |
| Write a 128 KiB string on every iteration | output | about 3 milliseconds |
| Compile a template at the size limit | nothing | 4 to 35 milliseconds |
| A listing page: 1000 items, each with 5 tags | nothing | 1.2 milliseconds; it needs 1/4681 of the work budget |

So a template written to spend the whole work budget takes seconds of CPU per render. That is
a template you trusted: review loops over large values as you review any code. Lower
`Limits::with_work` for engines whose templates nobody reviews, and use the restricted engine
for authors you do not trust.

Compiles run one at a time per engine, and the compiled-template cache is bounded, so memory
does not grow with the number of distinct templates rendered. [Caching](caching.md#size) has
its sizes. The engine also keeps one program for the last template it rendered.

## What is not covered

- Making a hostile author's output safe for other users' browsers. Sanitize or isolate that
  output elsewhere.
- The helpers, directives and components the application registers. They are code that handles
  untrusted data; review them like any other.
- The view files behind the loader.
- Errors and logs. An enabled `@dd` returns an error that holds the dump of its arguments, and
  a helper can put a data value into an error. Do not show or log errors where users or others
  can read them.

The full model, with the measurements and the fuzz targets, is in `design/threat-model.md` in
the repository.
