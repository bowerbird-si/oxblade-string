# Caching

A compiled template is reused while its key and its content are the same and its reuse time has
not passed. PHP writes each compiled template to a file; this crate holds it in memory.

## Keys

| Template | Key |
| --- | --- |
| String, with a key | The `cache_key` given: `StringTemplate::with_cache_key`. |
| String, without a key | `md5` of the template, as PHP derives it; `md5('_empty_template_')` for an empty template or `"0"`. |
| Model field | `md5('db_' . table . '_' . field . '_' . id)`, lower-cased, with `-` and `.` replaced by `_`, as PHP's `getCompiledPath` derives it. |

`StringTemplate::effective_cache_key` and `db_cache_key` return these strings.

## Reuse rules

PHP's rules decide when a compiled template is compiled again:

- `setForceTemplateRecompile(true)` makes every render compile. Here: `StringBlade::set_force_recompile`.
- A reuse time of zero compiles on every render.
- Without a compiled template for the key, it is compiled.
- Otherwise the template is reused until its reuse time has passed since it was compiled.

The reuse time of a string template is its own (`StringTemplate::with_expires_after`), or the
engine's default: 300 seconds, as PHP's `blade.secondsTemplateCacheExpires`. Set the default
with `CacheOptions::with_default_expires`; the Laravel provider reads
`STRING_BLADE_CACHE_TIMEOUT`.

For a model field, the `cache` setting of `DbOptions` decides whether the compiled template is
reused at all. In PHP the setting changes only what `isExpired()` reports, and `DbView` rewrites
its file on every render either way, so the output is the same.

`StepClock` gives the engine a clock the test moves, so a reuse time can be tested without
waiting. Times are whole seconds, as in PHP.

## One difference: an edit is always seen

PHP keeps one compiled file per key and never compares content. A reused key with a changed
template renders the **old** template until its reuse time ends. This crate stores the digest of
the template with its compiled form and reuses it only for the same content, so an edited
template is seen at once under any key.

## Size

The cache holds at most 256 compiled templates and 8 MiB of template source, least recently
used first: `CacheOptions::with_max_entries` and `with_max_bytes`. A template larger than the
byte limit is compiled on every render and not kept. The engine keeps one further compiled
template. Memory does not grow with the number of distinct templates an application renders.
