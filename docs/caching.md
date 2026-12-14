# Caching

How oxblade-string caches compiled templates in memory, derives PHP-compatible cache keys, and decides when to recompile.

## Keys

| Template | Key |
| --- | --- |
| String, with a key | The `cache_key` you give: `StringTemplate::with_cache_key`. At most 1024 bytes; a longer key is refused when the template is rendered. |
| String, without a key | `md5` of the template, as PHP derives it; `md5('_empty_template_')` for an empty template or `"0"`. |
| Model field | `md5(strtolower(str_replace(['-', '.'], '_', 'db_' . table . '_' . field . '_' . key)))`, PHP's `getCompiledPath`. Only ASCII letters are lower-cased. |

`StringTemplate::effective_cache_key` and `db_cache_key` return these strings.

## One entry per key, checked by content

An entry stores a digest of the original source and the source after hooks and template
directives. Reuse requires matching source, compile settings and span file ID. An edited
template is seen at once under any key.

## When a string template is compiled again

A render reuses the key's entry unless one of PHP's rules says it is expired:

- `setForceTemplateRecompile(true)` makes renders compile again. Here: `StringBlade::set_force_recompile`.
- A reuse time of zero compiles on every render: the template's own (`StringTemplate::with_expires_after`), or else the engine's default.
- The key has no entry, or holds other content.
- The entry's age has reached the reuse time: PHP's `time() >= filemtime + secondsTemplateCacheExpires`.

The engine's default reuse time is 300 seconds, PHP's `blade.secondsTemplateCacheExpires`:
`CacheOptions::with_default_expires`, or `STRING_BLADE_CACHE_TIMEOUT` with the Laravel provider.
Times are whole seconds, as in PHP.

`StringBlade::compiles` is how many templates the engine has compiled. The tests of the reuse
rules count compiles through it.

```rust
use std::time::Duration;
use oxblade::loader::MemoryLoader;
use oxblade_string::{CacheOptions, StringBlade, StringTemplate};

let cache = CacheOptions::default()
    .with_default_expires(Duration::from_secs(600))
    .with_max_entries(128)?
    .with_max_bytes(4 * 1024 * 1024)?;

let blade = StringBlade::builder(MemoryLoader::new())
    .cache(cache)
    .build()?;

let tpl = StringTemplate::new("Hello {{ name }}")
    .with_cache_key("greeting")
    .with_expires_after(Duration::from_secs(60));
let _html = blade.render(&tpl, &serde_json::json!({ "name": "Ada" }))?;
```

## oxblade's own program

oxblade keeps the program of the last template it rendered under `<string>`. A render whose
source is byte-identical to the previous render's takes that program without asking this crate:
it compiles nothing, whatever the key, the reuse time or the force switch say. The output is
the same, because the program is. After a different template, the rules above apply again.
An engine with an unkeyed source hook is the exception: oxblade asks this crate on every
render there.

Rendering the same unchanged template again and again is therefore the cheap case: one compile.

## Model fields

`DbOptions::with_cache` decides whether a compiled model field may be reused:

- On: the entry is reused while the content is the same and the row's `updated_at` is older
  than the entry. PHP's rule is `strtotime($model->updated_at) >= filemtime`: a row updated at
  the entry's own second is expired. A successful render dates the entry as of that render, as
  PHP rewrites its compiled file on every render. A row without `updated_at` is never expired.
- Off, the default: the template is compiled again on every render.

When the [unchanged-root shortcut](#oxblades-own-program) supplies the program, the
database entry keeps its previous timestamp. A later render can compile once more if the
database row was updated in the meantime. Rendered bytes are the same.

In PHP the setting changes only what `isExpired()` reports. `DbView` rewrites its compiled file
on every render either way.

## Size

The cache holds at most 256 compiled templates and 8 MiB of template source, keys included,
least recently used first: `CacheOptions::with_max_entries` and `with_max_bytes`. A template
larger than the byte limit is compiled on every render and not kept. Memory does not grow with
the number of distinct templates an application renders.

## Threads

The engine's compiler turns one string template at a time into a program, in every engine of
the process. Included views, and the steps before that final compilation, are not serialized,
so concurrent renders can multiply that part of the work.
A render takes the program it uses together with the checks that admit it, under the cache's
lock, so another render replacing the key's entry in between cannot change what it renders.

## Restricted templates

Each `RestrictedBlade` keeps up to eight programs under exact source bytes and the engine's
fixed compile policy. String and model renders of the same source share a slot. Cache keys,
reference keys and expiration times on `StringTemplate` apply to `StringBlade`.

An entry holds at most 64 KiB of key text and oxblade retains at most 2 MiB of compiled state
per entry. A miss evicts the least recently used entry without active callers. If every
entry is in use, a new source returns `ErrorKind::Limit(LimitKind::Render)`. Concurrent renders
of the same source share one slot and run in turn. Every call validates its own data.
`check_str` can reuse an existing entry and leaves the cache size alone on a miss.
