# Threat model

Who can make this package do something bad, and what stops them. Read it with the crate docs
(`crates/oxblade-string/src/lib.rs`) and the decisions in `decisions/`.

## What the package does

It hands a Blade template to the oxblade engine and returns the HTML. It has two engines:

- `StringBlade` renders templates the application trusts, from a string (`StringTemplate`) or
  a model field (`DbTemplate`), on an oxblade `Environment` with its own registrations, over a
  loader the application chooses.
- `RestrictedBlade` renders templates from authors the application does not trust, on oxblade's
  `RestrictedEnvironment` under `RestrictedPolicy::v1`.

## Assets

- The server: its files, secrets, database and anything reachable from Rust code a template can
  call.
- The application's data: what a template can read, and what it prints.
- Availability: CPU, memory and time of the process.

## Trust boundaries

| Input | On `StringBlade` | On `RestrictedBlade` |
| --- | --- | --- |
| The template source | Trusted. It is code. | Untrusted. Admitted by the policy before anything runs. |
| View data | Untrusted values. `{{ }}` escapes them; a field is markup only when declared, or through the constructs below. | Untrusted values. Always HTML-escaped. |
| Views behind the loader | The application's files. Source bytes are capped before parsing. | None: no loader. |
| A model field | Trusted. It is a template. | Untrusted, if the application renders it here. |
| The request passed with `render_with_request` | The application's values. Their measured payload and nesting are capped before rendering. | None: no request. |

## Attackers and controls

### 1. Someone who controls a data value

Goal: markup injection (cross-site scripting) through a value a template prints.

- `{{ value }}` escapes HTML, including existing entities (double encoding, as PHP's `e()`).
- A raw echo (`{!! value !!}`) of plain JSON data is a render error, except for null, which
  prints nothing.
- `render_with_markup` prints a declared field as it is, through `{{ }}`, `{{{ }}}` and a raw
  echo. The application sanitizes it first when its origin is not trusted.
- These print without escaping on `StringBlade`: a declared field, `@lang` and `@choice` (the
  translation, as Laravel's directives do), `@json` and `@js` as directives and as expressions
  (encoded text), and a request value the application itself made trusted markup. Each is
  listed in `docs/security.md`; the `render` fuzz target holds a canary that no other spelling
  may print, and a test pins each construct a template reaches without application registrations.
- On `RestrictedBlade` a raw echo is refused and every echo escapes. The `restricted` fuzz
  target holds the same canary.
- Data is JSON only. It cannot carry a callable or an object with methods into the template.
- `StringBlade` accepts signed and unsigned 64-bit integers. `RestrictedBlade` validates numbers
  against its policy's signed 64-bit integer range during preflight.

### 2. Someone who controls the template

- On `StringBlade` the template is code, as in both PHP packages. The documentation says so at
  every introduction of the engine. What limits such an author anyway:
  - No PHP. `@php` and `<?php` are compile errors in oxblade.
  - Compiled programs stay in memory. Views are resolved by the application's loader.
  - Only what the application registered is callable, plus oxblade's built-ins. The engine
    does not inherit the application's other services.
  - Includes and layouts resolve through the loader and nothing else.
  - `@dump` and `@dd` do nothing unless the application turns oxblade's debug directives on.
- On `RestrictedBlade` the policy decides before anything runs. Accepted: literal text,
  escaped and legacy echoes of scalars, `@if` and `@unless`, `@foreach` and `@forelse` over an
  array of the data, six inline boolean directives, and expressions of literals, fields,
  optional fields (`a?.b`) and indexes, `!`, `??`, `&&`, `||`, `==` and `!=`. Refused:
  everything else, with a location. The crate adds no registration and no allow-list to the
  policy.
- Restricted mode is not a sanitizer: the template's literal text is markup.

### 3. Someone who can make the application render a large or hostile input

Goal: denial of service. Every render is bounded before and during execution, with the single
deletion-sparse `IndexMap` clone caveat noted below (`bowerbird-si/oxblade#194`).

| Bound on `StringBlade` | Default | Checked |
| --- | --- | --- |
| Template source | 256 KiB | Before anything is copied, hashed or parsed (`ErrorKind::Limit`). |
| Data, as JSON | 256 KiB | Before anything reads the data recursively, with a writer that stops at the limit. |
| Data nesting | 64 levels | By a walk that does not recurse, before serialization. |
| Request facts | 256 KiB and 64 levels | Before rendering, with early byte, depth, and `capacity()` checks on borrowed values (see the deletion-sparse `IndexMap` clone caveat below). |
| Source of each included view | 256 KiB | After loader lookup, before parsing or compilation. |
| Output | 1 MiB | By the engine, across the root and all nested views. |
| Loop iterations | 20 000 | By the engine. |
| Items in a collection during a render | 100 000 | By the engine, while a render runs. The number of entries in the data is not checked on its own. |
| View depth | 64 | By the engine. |
| Evaluation work | 2^27 work units | By the engine's work meter. `with_work` refuses oxblade's unlimited value. |

| Bound on `RestrictedBlade` | Checked |
| --- | --- |
| Template source | At most 64 KiB, by the policy. |
| Data | At most 32 levels deep, 4096 entries in one container and 16 384 values in all, by the policy. |
| Preparation, compile and evaluation | Finite phase budgets, by the policy. |

- The data check runs two passes: a walk without recursion that stops at the first value past
  the depth limit or as soon as a lower bound of the JSON size passes the limit, then the exact
  size through a writer that stops at the limit. A container's entries are counted before any
  is queued, so a wide value is refused without holding its width. The recursion of the second
  pass is bounded by the first. Parsing JSON from text is the caller's step, and `serde_json`
  limits its own depth.
- The data's size is its JSON length, keys included, plus the name, the text and one byte for
  each markup entry.
- The engine's compiler turns one string template at a time into a program, in every engine
  of the process. Included views, and the steps before that final compilation (source hooks,
  lexing, directive expansion), are not serialized, so concurrent renders can multiply that
  part of the work.
- Nothing of the render in progress is held while the compiler runs. An echo-source transform
  may render on the same thread, on this engine or on another, and a compile started inside a
  compile does not take the lock twice.
- The compiled-template cache holds at most 256 entries and 8 MiB of template source with their
  keys, least recently used first. A template over the byte limit is compiled on every render
  and not kept. oxblade keeps one further program per view name.
- The include cap covers source returned by the application's loader. Reads and allocations
  inside that loader are the application's responsibility. Included output draws from the
  same engine budget as root output.
- The request check counts strings and keys by their UTF-8 bytes, charges for each live value,
  ability, and reported excess container capacity (`capacity()`), walks at most 64 layers, and
  stops at the byte cap. Once preflight passes, `prepare` preserves oxblade's private host-only
  `context_attachments` with one `RequestContext::clone()` and then replaces all native maps and
  lists with freshly bounded storage containing only live entries before oxblade evaluates (so
  repeated nested renders never copy sparse tables). Caveat: for an `IndexMap` made sparse by
  deletions where `capacity()` is smaller than its internal hash-table bucket count, that initial
  `RequestContext::clone()` still copies the caller's bucket array once until oxblade exposes a
  host-state-only clone (`bowerbird-si/oxblade#194`). Opaque values are refused. Application code
  controls attachments and external budgets.

What a render can cost, measured in a release build on the build box, oxblade 0.5.2, with the
defaults on `StringBlade`:

| Template | Stopped by | CPU time |
| --- | --- | --- |
| Sort an array of 60 000 numbers in a loop | work | 3.1 to 3.4 seconds |
| Upper-case two 128 KiB strings and compare them, in a loop | work | 1.6 to 1.8 seconds |
| Replace inside a 128 KiB string, in a loop | work | 0.8 seconds |
| Compare two 128 KiB strings in a loop | work | 7 to 11 milliseconds |
| Compare a 255 KiB string with itself in a loop | work | about 3.3 milliseconds |
| Concatenate five 128 KiB strings in a loop | work | 4 to 5 milliseconds |
| Write a 128 KiB string on every iteration | output | about 3 milliseconds |
| Compile a template at the size limit | nothing | 4 to 35 milliseconds |
| A listing page: 1000 items, each with 5 tags | nothing | 1.2 milliseconds; it needs 1/4681 of the work budget |
| Data of 523 KB | data size | about 0.13 milliseconds, before any render |

On `RestrictedBlade`, inside its ceilings: a three-deep loop over 4096 items was stopped in
0.2 milliseconds, and a template at the size limit made of echoes in 0.4 milliseconds.

### 4. Someone who controls the cache key

Goal: make the engine render another template, or grow its memory.

- A key is reused only for the same content: the digest covers the template as given and as
  the engine prepared it (decision 7). Reuse also requires matching compilation settings and
  the span file ID.
- Keys derived from PHP's recipes use MD5, to reproduce PHP's strings. MD5 is not used for
  anything that needs a secure hash; a collision cannot make the engine render another
  template, because the content digest is checked.
- A key given by the application is at most 1024 bytes, checked before anything copies it, and
  its bytes count against the cache's byte limit. A template over the size limit is refused
  before any key is derived from it.
- A render takes the program it uses under the cache's lock with the checks that admit it, and
  refreshes only the entry it rendered. A refresh never moves an entry's time backwards.
- A missing model field is an error.
- The restricted cache is local to the fixed policy of each engine and keys entries by optional
  caller scope (`RestrictedBlade::render_scoped`, up to 1024 bytes) and exact source bytes after
  checking the 64 KiB source cap. Use `render_scoped` when multiple tenants share a single
  instance (such as Laravel's singleton) so callers do not share slots. It holds eight entries.
  Each uses oxblade's single slot with a 2 MiB retained program cap; the wrapper also holds up to
  64 KiB of source text plus up to 1 KiB of scope text per entry. A miss can evict the least
  recently used entry without active callers. A miss when every entry is active returns a typed
  limit error.
- The restricted cache lock never covers compilation or evaluation. Each active slot
  serializes calls to its own policy environment. A separate bounded policy environment
  checks cold sources without populating the cache. Oxblade validates every render's data
  under its policy, including hits.

## Fuzz targets

`fuzz/` has four `cargo-fuzz` targets with committed seeds; `fuzz/README.md` has the commands
and the counts of the last run, on 2026-12-10: `render`, `restricted`, `limits` and
`cache_keys`, each 90 seconds, without a crash, a timeout or a failed invariant.

## Dependencies

`oxblade` renders; `serde_json` holds the data; `md-5` derives PHP's key strings; `sha2`
checks content; `laravel-rust` is optional, for the provider. `deny.toml` allows one licence
exception, the Unicode data of `finl_unicode`, which the engine's Markdown support uses.
