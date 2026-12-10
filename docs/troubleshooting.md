# Troubleshooting

Symptom, cause and fix for the failures you are most likely to meet.

## `expected an expression`

**Symptom.** A render fails with `expected an expression` at the start of an echo, such as
`<string>:1:4` after `{{ `.

**Cause.** The template uses PHP's syntax, `{{ $name }}`. A `$` starts no expression in
oxblade, so the template does not compile.

**Fix.** Write `{{ name }}`. oxblade expressions are Rust-style.

## `undefined variable or constant`

**Symptom.** A render fails with `undefined variable or constant`, naming the variable and its
position, such as `<string>:1:4`.

**Cause.** The template reads a field the data does not have. A missing field is an error, not
an empty string.

**Fix.** Pass the field, or write `{{ name ?? '' }}` for one that may be absent.

## `raw echo requires trusted HTML`

**Symptom.** `{!! field !!}` fails with `raw echo requires trusted HTML`.

**Cause.** The data is plain JSON, and a raw echo on plain data is an error, except for null,
which prints nothing: the crate never prints a plain value as markup.

**Fix.** If you produced the markup yourself, declare the field when you render:

```rust
let html = blade.render_with_markup(
    &template,
    &data,
    &[("field", "<b>trusted</b>")],
)?;
```

Otherwise use `{{ field }}`, which escapes.

## `expected bool, got list`

**Symptom.** A render fails with `expected bool, got list`, `got string`, `got i64` or
`got None`.

**Cause.** The condition is not a boolean: `@if(items)`, `@if(name)` or `@unless(items)`. PHP
decides by truthiness; oxblade expressions are Rust-style and a condition is a boolean.

**Fix.** Say what you mean: `@if(items.len() > 0)`, `@if(n != 0)`, or for a string
`@if(name != '' && name != '0')`. `@isset` and `@empty` keep PHP's meaning, so `@empty(items)`
and `@isset(name)` work as in PHP.

## `PHP is not supported in Rust Blade`

**Symptom.** A template with `@php … @endphp` or `<?php … ?>` does not compile.

**Cause.** oxblade has no PHP.

**Fix.** Compute the value in Rust and pass it in the data, or register a helper. For a
statement inside a template use `@let(mut n = 1)` and `@code(n += 1)`.

## `CSRF requires a session token`

**Symptom.** `@csrf` fails, and `@error`, `@env` and `session()` see no request.

**Cause.** PHP's helpers read the request themselves. Here a template sees request facts only
when the application passes them.

**Fix.** Render with `render_with_request` and build an `oxblade::engine::RequestContext` with
the session (`_token` in it), the errors, the user and the environment. Without a request the
environment is `production`.

## `the template is larger than the template size limit`

**Symptom.** `ErrorKind::Limit(TemplateBytes)`, named `string template <too large>`.

**Cause.** The template is over 256 KiB. The limit is checked before anything reads the
template, so no key is derived from it and the error carries no key of its own.

**Fix.** Split the template, or raise the limit for an engine whose templates you trust:
`Limits::default().with_template_bytes(512 * 1024)`.

## `the data is larger than the data size limit` or `nests deeper than 64 levels`

**Symptom.** `ErrorKind::Limit(DataBytes)` or `ErrorKind::Limit(DataDepth)`.

**Cause.** The data serializes to more than 256 KiB, or nests deeper than 64 levels. Both are
checked before anything reads the data recursively.

**Fix.** Pass what the template reads, not the whole row or response. Or raise
`Limits::with_data_bytes`. The depth is fixed.

## `an integer in the data is above`

**Symptom.** `ErrorKind::InvalidData` with a message that starts with `an integer in the data
is above`.

**Cause.** The data holds an integer above 9 223 372 036 854 775 807. oxblade prints such a
number through a float, which changes its last digits, so the crate refuses it rather than
print it wrongly.

**Fix.** Pass large identifiers as strings, or keep them within the signed 64-bit range.

## `a cache key is at most 1024 bytes`

**Symptom.** `ErrorKind::Config` when a template with a long `cache_key` is rendered.

**Cause.** The cache would hold every byte of the key.

**Fix.** Give a short key, or none: a key is then derived from the template.

## `view not found`

**Symptom.** `ErrorKind::Load`, `view not found at <string>:1:1` or at an included view's name.

**Cause.** `@include` or `@extends` names a view the loader does not have, or the template
includes `<string>`, the name of the template being rendered, which is served once per render.

**Fix.** Check the view's name against the loader's views. For `FilesystemLoader` a view named
`partials.row` is `partials/row.blade.html` under the loader's directory.

## The same template is never compiled again

**Symptom.** `compiles()` stays at 1 while you render the same template with the force switch
on or a reuse time of zero.

**Cause.** oxblade keeps the program of the last template it rendered under `<string>` and
serves a byte-identical source from it without asking this crate.

**Fix.** Nothing to fix: the output is the same because the program is. After a different
template, the reuse rules apply again. See [Caching](caching.md#oxblades-own-program).

## A restricted template is refused

**Symptom.** `RestrictedBlade::render_str` fails with a `restricted.…` message and a location.

**Cause.** The template uses something outside the restricted language: a raw echo, `@php`, a
function call, `@include`, a component, `@for` or arithmetic.

**Fix.** Keep to the language in [Security](security.md#restricted-mode), or move the logic
into the data. `check_str` finds the first refusal without rendering.
