# Security

Choose between `StringBlade` and `RestrictedBlade`, enforce render limits and control trusted raw HTML.

## A template is code

`StringBlade` renders templates as both PHP packages do: it compiles the template and runs it.
A template decides what is printed and calls every helper, directive, condition and component
registered on its engine, and oxblade's built-ins. It includes every view the loader finds.

- Render only templates you trust, as you would run only code you trust.
- Templates stored in a database are code. Review them like code, and keep write access to them
  to the people who may deploy code.
- For a template from an author you do not trust, use `RestrictedBlade`.

The engine enforces these boundaries:

- Run PHP. `@php` and `<?php` are compile errors in oxblade.
- Compiled templates stay in memory.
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
  must be a scalar or null; null prints nothing.
- `@if … @elseif … @else … @endif` and `@unless … @endunless`.
- `@foreach (item in items) … @endforeach` and `@forelse (item in items) … @empty … @endforelse`,
  over a JSON array of the data.
- `@checked`, `@selected`, `@disabled`, `@readonly`, `@required` and `@bool`.
- Expressions of literals, fields of the data and loop items, `!`, `??`, `&&`, `||`, `==` and
  `!=`.

A field or an index that is not there is an error, unless the lookup is optional or `??`
follows it. `a?.b` and `items[3]?.x` give null for what is missing, so `{{ a?.b }}` prints
nothing; `{{ a?.b ?? 'none' }}` and `{{ missing ?? 'none' }}` print the fallback.

Everything else is refused with an error that names the line and column: raw `{!! … !!}`,
`@php`, `@let` and `@code`, every function and method call, `@include`, components, sections,
`@for` and `@while`, arithmetic. The engine has no registrations, no loader and no request.

The policy fixes its own ceilings, and this crate adds none: a template of at most 64 KiB, and
data at most 32 levels deep, with at most 4096 entries in one container and 16 384 values in
all. It caches up to eight admitted programs under the exact source. The restricted policy
checks render data and budgets on every invocation. Measured in a release build, a three-deep
loop over 4096 items and a template at the size limit made of echoes were each stopped within
0.4 milliseconds.

What restricted mode does not do: sanitize markup. The template's own literal text is markup,
and its author chooses the context each echo sits in. Escape or isolate the output when hostile
authors write content that other users see.

## Data values

`{{ value }}` escapes HTML, including existing entities, as PHP's `e()` does. On `StringBlade`
these print without escaping, and each needs the application's decision:

| Construct | Prints without escaping when |
| --- | --- |
| `{!! field !!}` | The field was declared with `render_with_markup`. On plain data it is a render error, except for null, which prints nothing. |
| `{{ field }}`, `{{{ field }}}` | The field was declared with `render_with_markup`. |
| `@lang(key)`, `@choice(key, count, replacements)` | Always. A translation is printed as markup, as Laravel's directives do, and a missing translation is the key itself. |
| `@json(value)`, `@js(value)`, `{{ json(value) }}`, `{{ js(value) }}` | Always, as encoded text. The defaults encode `<` and `>` so the result is safe inside a script. Explicit JSON flags replace the defaults. The JavaScript encoder always adds Laravel’s required escaping flags. |
| A request value | The application put markup the engine trusts into the request, with `Value::html`. |

To print a JSON field as raw markup, declare it with `render_with_markup`. Sanitize it first when it comes from
someone you do not trust. Never pass data a user wrote as the key of `@lang` or `@choice`, or
in their replacements: write `{{ __(key) }}`, which escapes the result.

StringBlade prints unsigned 64-bit integers exactly with oxblade 0.6.1. Numbers outside the
signed and unsigned 64-bit integer ranges are refused when supplied as arbitrary-precision
integers. RestrictedBlade keeps its policy's signed 64-bit integer range.

## Request facts

PHP helpers read the request themselves: `@csrf`, `@error`, `@env`, `session()`. A template
sees request facts only when the application passes them with `render_with_request`: the
session, the validation errors, the user and the environment name. Without them `@csrf` fails
for lack of a session token, and the environment is `production`. A user in the request reaches
`@auth`, `@guest` and `auth_user` inside them; there is no `auth()` function.

Request facts have a separate 256 KiB cap and a 64-level nesting ceiling. The cap counts raw
UTF-8 bytes for the environment, locale, map keys, ability names and plain or HTML strings.
Each value and each ability takes one additional byte. Native integers and floats take eight
payload bytes, and JSON numbers use their serialized byte length. This check walks borrowed
data before oxblade copies it. Pass plain values or borrowed JSON. Application engine objects
have no bounded representation and return `ErrorKind::InvalidData`. The app supplies and
budgets its own request attachments.

## Limits

Every render on `StringBlade` uses these limits:

| Bound | Default | Set with |
| --- | --- | --- |
| Template source | 256 KiB | `Limits::with_template_bytes` |
| Data, as JSON | 256 KiB | `Limits::with_data_bytes` |
| Data nesting | 64 levels | fixed |
| Request facts | 256 KiB | `Limits::with_request_bytes` |
| Source of each included view | 256 KiB | `Limits::with_included_view_bytes` |
| Output of a render including nested views | 1 MiB | `Limits::with_output_bytes` |
| Loop iterations of a render | 20 000 | `Limits::with_iterations` |
| Items in a collection during a render | 100 000 | `Limits::with_expansion` |
| Depth of nested views | 64 | `Limits::with_depth` |
| Evaluation work | 2^27 work units | `Limits::with_work` |

The template size and the data depth and size are checked before anything is parsed or read
recursively. The data's size is its JSON length, keys included, plus the name, the text and
one byte for each markup entry. The others are the engine's budgets while a render runs; the
number of entries in the data is not checked on its own, only what a render does with them. A limit is an
`ErrorKind::Limit`. `with_work` refuses `usize::MAX`, which oxblade reads as unlimited: a
render here is always bounded.

An oversized included view returns `ErrorKind::Limit(LimitKind::IncludedViewBytes)` before
the engine parses its source. The application loader owns the lookup and any read or allocation
needed to return the source. Use trusted view files and keep the loader's own reads bounded
when it can retrieve large inputs. Nested views spend the render's shared output budget,
including bytes buffered or copied during rendering.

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

The engine's compiler turns one string template at a time into a program, in every engine of
the process. Included views, and the steps before that final compilation (source hooks, lexing,
directive expansion), are not serialized. The compiled-template cache is bounded, so memory does not grow with the
number of distinct templates rendered. [Caching](caching.md#size) has its sizes. The engine
also keeps one program per view name, including the last template it rendered.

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
