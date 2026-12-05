# oxblade-string: plan

Crate `oxblade-string`, repository `bowerbird-si/oxblade-string`. Linear GIN-4778 (string, tracks the
work) and GIN-3924 (database; the same crate covers it). Kit `kit-v0.2.8` (`20bae50`).

## 1. Upstream pins

| Package | Release | Commit | Licence | Framework constraint |
| --- | --- | --- | --- | --- |
| `wpb/string-blade-compiler` (SBC) | 6.0.3 (2020-12-18) | `89fa88cd782c05d4eabd7b18273a14f6490fba09` | MIT (LICENSE file) | `laravel/framework ^6|^7|^8`, `php ^7.2|^8.0` |
| `flynsarmy/db-blade-compiler` (DBC) | v9.0.2 (2024-02-05) | `b60df2022e047198bd46ca15463c7349c47cd31e` | MIT (declared in composer.json and README; the repository has never had a licence file) | `php >=7.1` only |

Both are MIT, so code may be translated (`parity.toml` `[upstream] license = "MIT"`). `parity.toml`
takes one `[upstream]`: SBC is the primary (it also owns the fixtures); DBC is recorded in
`[environment.packages]`, in NOTICE with the licence facts above, in the README's first sentence and
credits, and in every DBC ability row (`upstream = "flynsarmy/db-blade-compiler: DbView::make(...)"`).

**Oracle install of SBC.** SBC's `laravel/framework ^6|^7|^8` cannot resolve next to Laravel 13. The
conformance project pins its source with a canonical `package` repository whose `dist.url` is the
GitHub zipball of commit `89fa88cd` (the same URL and reference Packagist lists) and whose `require`
keeps `php` and drops only the framework constraint. `composer.lock` records the reference. The
reason is written in `conformance/README.md`. The DBC needs nothing special.

## 2. What the PHP packages do (read at the pinned commits)

### SBC
- `view(['template' => $blade, 'cache_key' => ?, 'secondsTemplateCacheExpires' => ?, 'templateRefKey' => ?], $data, $mergeData)`
  returns a `StringView` (extends `Illuminate\View\View`): `render()`, `with()`, ArrayAccess, shared
  data, creators. A string view resolves `@include` and `@extends` through the application's view finder.
- Keys: `cache_key` defaults to `md5($template)` (an empty template uses `md5('_empty_template_')`);
  the compiled file is `view.compiled/sha1($cache_key).php`.
- Invalidation (`StringBladeCompiler::isExpired`): forced by `setForceTemplateRecompile(true)`; no
  compiled file; `secondsTemplateCacheExpires == 0`; or `time() >= filemtime + secondsTemplateCacheExpires`.
  The TTL comes from the view array or `config('blade.secondsTemplateCacheExpires')`
  (env `STRING_BLADE_CACHE_TIMEOUT`, default 300). **A reused `cache_key` with changed content keeps
  rendering the old compiled template until it expires**: PHP never compares content. [verify]
- A missing `cache_key` inside `getCompiledPath` becomes a random 40-character key.
- `compile()` appends ` ?>` when needed and a `/**PATH {$templateRefKey} ENDPATH**/` comment.
- Config: `blade.autoload_custom_directives` (env `STRING_BLADE_AUTOLOAD`, default false) copies the
  file compiler's custom directives to the string compiler in the provider's `boot()`.
- The string compiler is a separate instance: directives registered on `Blade::` are not seen by
  string templates unless autoloaded or registered on `StringBlade::` too.
- Deprecated and without effect upstream: `setRawTags`/`setContentTags`/`setEscapeTags`,
  `setDeleteViewCacheAfterRender`, `setContentTagsEscaped` (documented only; no method exists).
- Public but unrelated to rendering: `StringView::is_timestamp()`.
- `@php … @endphp` and `<?php ?>` in a template run PHP: every string template is code.

### DBC
- `DbView::make(Model $model, $data = [], $mergeData = [], $content_field = null)->field('x')->with([...])->render()`.
  `content_field` defaults to `config('db-blade-compiler.model_default_field')` (`content`).
- The field name is written to the dynamic property `config('db-blade-compiler.model_property')`
  (`__db_blade_compiler_content_field`); `compile()` reads `$model->{$property}` then `$model->{$column}`.
- Cache key: `md5(strtolower(str_replace(['-', '.'], '_', 'db_' . getTable() . '_' . $field . '_' . <id>)))`.
  `<id>` is `$model->id` unless `primaryKey` is readable, then its name or `implode('_', primaryKey)`.
  [verify which branch runs on Laravel 13: `primaryKey` is protected, so `is_null($model->primaryKey)` is expected to be true]
- Invalidation: `config('db-blade-compiler.cache')` false (default) always recompiles. With cache on:
  recompile when the compiled file is missing or `strtotime($model->updated_at) >= filemtime`. A model
  without `updated_at` [verify: `strtotime(null)` is false, so never expired]. **Content changes with an
  unchanged `updated_at` are not seen.**
- The compiler copies the application Blade compiler's tags, extensions and custom directives in its
  constructor, so templates see the application's directives.
- Provider: merges config, singleton `DbView` aliased `dbview`, binds `DbBladeCompiler` with cache path
  `storage_path('app/db-blade-compiler/views')`, publishes the config file and a views `.gitkeep`.
- `DbView extends Illuminate\View\View`: ArrayAccess (`offsetExists/Get/Set/Unset`, v9.0.0),
  `nest()`, `gatherData()` (application shared data, Renderables rendered),
  `render(callable $callback = null)` (callback may replace the response; view state is flushed).

## 3. Design

One crate, two Cargo features:

- `blade` (default): the engine on `oxblade 0.2`. Framework-free.
- `laravel`: `laravel-rust 0.2` (`default-features = false`) for the service provider and config.
  No dependency on the framework's `database` feature (laravel/rust-framework#419); the model side is a
  trait the application implements.

### 3.1 Core types

```rust
/// A Blade template held in memory, with the options of PHP's view([...]) array.
#[non_exhaustive]
pub struct StringTemplate {
    pub source: Arc<str>,
    pub cache_key: Option<Arc<str>>,      // PHP cache_key
    pub expires_after: Option<Duration>,  // PHP secondsTemplateCacheExpires; zero recompiles every time
    pub ref_key: Option<Arc<str>>,        // PHP templateRefKey: names the template in diagnostics
}
impl StringTemplate {
    pub fn effective_cache_key(&self) -> String;  // PHP: md5($template), md5('_empty_template_') when empty, or the key given
}

pub struct StringBlade<L = MemoryLoader> { /* Environment<CacheLoader<L>>, policy, limits, cache, clock */ }
impl StringBlade<MemoryLoader> { pub fn new() -> Self; }                 // restricted (the default)
impl<L: Loader> StringBlade<L> {
    pub fn policy(self, policy: Policy) -> Self;
    pub fn limits(self, limits: Limits) -> Self;
    pub fn cache(self, cache: CacheOptions) -> Self;                      // PHP secondsTemplateCacheExpires default lives here
    pub fn clock(self, clock: Clock) -> Self;
    pub fn db_options(self, options: DbOptions) -> Self;                  // PHP db-blade-compiler config
    // Registrations. In restricted mode each call also permits that exact name.
    pub fn helper(self, name: &str, helper: Helper) -> Self;
    pub fn directive_fn(self, name: &str, callback: ...) -> Self;
    pub fn condition(self, name: &str, callback: ...) -> Self;
    pub fn component(self, component: ComponentRegistration) -> Self;
    pub fn component_prefix(self, prefix: &str, render: ...) -> Self;
    pub fn allow_function(self, name: &str) -> Self;                      // a built-in such as count()
    pub fn allow_directive(self, name: &str) -> Self;                     // a built-in the default denies
    pub fn allow_view(self, name: &str) -> Self;                          // @include, @extends, @each target
    pub fn creator(self, patterns: .., callback: ..) -> Self;             // trusted mode only
    pub fn composer(self, patterns: .., callback: ..) -> Self;            // trusted mode only
    pub fn extend(self, configure: ..) -> Self;                           // trusted mode only

    pub fn render(&self, template: &StringTemplate, data: &serde_json::Value) -> Result<String, Error>;
    pub fn render_str(&self, source: &str, data: &serde_json::Value) -> Result<String, Error>;
    pub fn render_db(&self, model: &dyn DbView, data: &serde_json::Value) -> Result<String, Error>;
    pub fn render_db_field(&self, model: &dyn DbView, field: &str, data: &serde_json::Value) -> Result<String, Error>;
    pub fn db_cache_key(&self, model: &dyn DbView, field: &str) -> String; // PHP getCompiledPath recipe
}
```

`MemoryLoader` is the default: no includes. `StringBlade::new(FilesystemLoader::new("resources/views"))`
lets trusted templates `@include` and `@extends` application views through any `oxblade::Loader`.

### 3.2 Render path

1. Data must be a JSON object (`view data must be a JSON object`), as oxblade's `render_json`.
2. The source must be at most `limits.template_bytes` (`Error::Limit`).
3. **Restricted mode only:** compile and validate (3.4). A rejection is `Error::Policy` and nothing runs.
4. Cache: look up the compiled program by key, digest and age (3.3). A miss compiles once through
   `Environment::compile_source` (the engine's own compiler, hooks and registrations).
5. `Environment::render_str(source, data)` renders. Includes and layouts resolve through the loader.
   The crate's `CacheLoader` implements `Loader::compile`: for the root source (name `<inline>`,
   `FileId(0)`) it returns the cached program, so the program that was validated is the program that runs.

`Environment::render_str` exists in oxblade 0.2.0. It passes the source itself (no mutable overlay, no
name clash between threads), gives the engine a one-entry cache for the last string, and names the view
`<inline>` in diagnostics (`… at <inline>:3:9`).

### 3.3 Cache and invalidation

- Key: `effective_cache_key()` (SBC) or the DBC recipe (3.5). Entries also store the SHA-256 of the source.
  **A key is reused only when the digest matches.** This is a deliberate difference: PHP renders the old
  template under a reused key (SBC until the TTL ends; DBC until `updated_at` moves). The port never
  renders stale content for a key.
- SBC age: `expires_after`, else `cache.default_expires` (300 s, PHP's default; `STRING_BLADE_CACHE_TIMEOUT`
  in the Laravel provider). Zero means no reuse. `force_recompile(true)` disables reuse until turned off.
- Bounded: `CacheOptions { max_entries: 256, max_bytes: 8 MiB }`, least recently used evicted first.
  The engine's own cache keeps one entry (`<inline>`), so memory does not grow with the number of templates.
- md5 is used only to derive PHP's key strings (dependency `md-5`, RustCrypto, `forbid(unsafe_code)`).
  SHA-256 for digests (`sha2`, as oxblade-icons). Neither is a security mechanism.
- `templateRefKey`, `cache_key` and the location travel in `Error` so a failure names the template.
  PHP writes the ref key into the compiled file; there is no file here.

### 3.4 Restricted mode (the default)

**Model.** PHP has no such mode: every Blade template is code. In oxblade a template cannot run PHP, but it
can echo raw data (`{!! !!}`, `@json`, `@js`, `js()`, `json()`), run statements (`@code`), call every helper
registered on the engine (including ones that read the request or act on it), inject services, and include
or render any registered view or component. A template that comes from a database, a user or a request must
not be able to do those things by default.

**Guarantee.** In restricted mode a template sees only the JSON data the caller passes (the engine's
default request context: no session, user, errors or config), and every byte that comes from data is
HTML-escaped, unless the application allowed the exact function, directive, component or view that produced it.

**Policy.**
- Echoes: `{{ }}` and the legacy `{{{ }}}`. Raw `{!! !!}` is rejected.
- Function calls (`foo(x)`): none, unless allowed by name. Built-ins are allowed per name (`count`), an
  application helper is allowed by registering it through `helper()`.
- Method calls on values (`name.uppercase()`): allowed. They are oxblade's built-in pure methods; the
  restricted engine registers no method adapters.
- Directives: an allow-list of vetted built-ins (conditionals and loops, `@break`, `@continue`, `@let`,
  `@unset`, `@verbatim`, sections, stacks and `@once`, `@class`, `@style`, the boolean attribute
  directives). Denied unless allowed: includes and layouts (`@include*`, `@extends*`, `@each`), components,
  `@inject`, `@use`, `@code`, `@php`, `@json`, `@js`, `@lang`, `@choice`, `@csrf`, `@method`, `@vite*`,
  `@dd`, `@dump`, the request directives (`@auth`, `@guest`, `@can*`, `@env`, `@production`, `@session`,
  `@context`, `@error`) and every custom directive.
- Unknown constructs are denied: the walker has a deny arm for every `#[non_exhaustive]` enum, so a
  construct a later oxblade version adds is rejected until it is reviewed.

**Trusted mode** (`Policy::trusted()`) is PHP's behaviour: the template is code and runs with everything
the engine registers. `creator`, `composer` and free-form `extend` are trusted-mode registrations.

**How it is enforced.** The validator walks the AST of the program that `Environment::compile_source`
returns for this environment: the same lexer, directive table, source hooks and registrations the engine
will use. It does not re-lex the template, so there is no second parser to disagree with the engine.
Sources are compiled once per key and the validated program is cached.

**What it depends on in oxblade.** `Environment::compile_source` is public and documented. The types it
returns live in doc-hidden modules: `oxblade::compile::Program::template()` and `oxblade::ast`.
`design/ARCHITECTURE.md` says hidden representations may change in patch releases, while decision WP27
made the AST enums `#[non_exhaustive]` for downstream crates. This is filed as an oxblade issue asking for
either a commitment for the AST returned by `compile_source`/`parse_source`, or a policy gate in the engine
(which would be the better home). Until then the port relies on those items, and its tests fail loudly if
they change.

**Not offered in restricted mode:** template directives (string expansions such as
`directive("badge", "<b>{{ $0 }}</b>")`) and `prepare_source`/`precompiler` hooks. oxblade compiles a source
that uses a template directive without calling `Loader::compile` (the validated program would be bypassed
for the cache, and the expansion's nodes could not be told apart from the template's own). Function
directives (`directive_fn`) are offered: the application's callback writes its own output.

### 3.5 Database views

```rust
pub trait DbView {
    fn table(&self) -> &str;                      // PHP $model->getTable()
    fn id(&self) -> Cow<'_, str>;                 // PHP $model->id (empty when absent)
    fn updated_at(&self) -> Option<i64>;          // Unix seconds; PHP strtotime($model->updated_at)
    fn field(&self, name: &str) -> Option<Cow<'_, str>>;  // PHP $model->{$column}
}
pub struct DbOptions { pub default_field: String /* "content" */, pub cache: bool /* false */ }
```

The application implements `DbView` for its model (about ten lines; shown in the docs). Parsing the
stored timestamp format stays with the model, which knows its time zone: PHP's `strtotime` is not ported.

- Key: `md5(strtolower(str_replace(['-', '.'], '_', "db_{table}_{field}_{id}")))`, compared with PHP in fixtures.
- `cache = false`: no reuse. `cache = true`: reuse while `updated_at < compiled_at` (whole seconds, as PHP
  compares `strtotime` with `filemtime`); recompile when `updated_at >= compiled_at` or nothing is cached.
  No `updated_at` means never expired [verify]. Digest check as in 3.3.
- `model_property` is not ported (Rust has no dynamic properties; the field is an argument). A model
  without the requested field is `Error::MissingField`; PHP renders an empty string with a deprecation [verify].

### 3.6 Laravel adapter (`laravel` feature)

```rust
pub struct StringBladeConfig { pub cache_timeout: u64 /*300*/, pub trusted: bool /*false*/, pub limits: Limits }
pub struct StringBladeServiceProvider;   // reads STRING_BLADE_CACHE_TIMEOUT and STRING_BLADE_TRUSTED,
                                          // builds Arc<StringBlade<FilesystemLoader>> over resources/views,
                                          // registers it in the container
```

The application adds `StringBladeConfig` to `Config` to change settings, as it does for `IconsConfig`.
A Laravel for Rust app cannot yet render a string through its `BladeEngine`: the framework builds a
`Template` only for a file the finder resolves, and the finder and shared data are not reachable from a
package. So in this release a string template has its own registrations, as PHP's does by default
(`autoload_custom_directives` is false), and `@include`/`@extends` resolve files under `resources/views`
in trusted mode. The framework gap is filed upstream (4.2). When it ships, a follow-up renders strings
through the application's engine with its helpers, translations and request facts.

### 3.7 Errors

`Error` is `#[non_exhaustive]`: `Policy { message, line, column, help }`, `Limit(String)`,
`Compile(oxblade::error::Error)`, `Load(oxblade::error::Error)`, `Render(oxblade::error::Error)`,
`MissingField { field }`, `InvalidData(String)`. `Display` and `std::error::Error` are implemented. PHP
throws `Illuminate\View\ViewException` (or `SyntaxError`, `InvalidArgumentException` for a missing view);
fixtures record the class and the message.

### 3.8 Limits

`Limits { template_bytes: 256 KiB, output_bytes: 1 MiB, iterations: 100_000, expansion: 100_000, depth: 64 }`
(the last three are oxblade's defaults). The size check runs before anything is parsed, so compile time is
bounded by the template size and by oxblade's own nesting limits (96). Output and work are the engine's
`Limits`. PHP has no limits: a documented difference.

## 4. Gaps

1. **oxblade (bowerbird-si/oxblade, filed by this session):** make the AST that `compile_source` and
   `parse_source` return a supported API for policy checks, or add a template policy to the engine.
2. **oxblade (same issue or a second one):** a source that uses a template directive is compiled without
   `Loader::compile`, and an environment with any source hook keeps no compiled programs between renders.
   In trusted mode with a template directive, every render recompiles. Reported; not worked around.
3. **Framework (laravel/rust-framework, generic wording, no package names, one per repository per day):**
   render a view from an in-memory template source, so any registered `Engine` can render it with the
   application's finder, shared data and helpers. Blocks 3.6's follow-up; the release does not wait for it.

## 5. Conformance

PHP is the oracle. `conformance/php` is a Composer project: `laravel/framework 13.45.0`, SBC 6.0.3 (1),
DBC v9.0.2. Each case runs in a fresh Laravel CLI application (UTC, frozen clock, `app.debug = false`),
with SBC's provider registered and DBC resolved from the container.

- `conformance/cases/string.json`, `db.json`: one case per call or scenario with a stable id. A case
  holds the PHP Blade string (`php`), the equivalent oxblade string (`rust`), `data`, optional `views`
  (files the template includes), `setup` (shared data, a directive on the string compiler, cache options)
  and, for DBC, the model (`table`, `id`, `updated_at`, fields).
- `conformance/fixtures/string.json`, `db.json`: for each case `out`, or `error` (class and message), plus
  the derived keys (`md5`, `getName()`), the view class, and `isExpired` under controlled conditions
  (compiled file missing, TTL 0, forced, mtime touched to now−2000 s or now−10 s with TTL 1000 s).
- Deterministic: keys and expiry use fixed offsets; the stale-content cases (same key, new content, TTL
  not ended; DBC with an older `updated_at`) record PHP's old output. The Rust test asserts the port's
  new output for those and names the case id.
- `tests/conformance.rs` renders every case through `StringBlade` in trusted mode and compares bytes,
  keys and expiry booleans; a failure prints the case id.
- `scripts/kit parity regenerate` runs `conformance/generate.sh` in the pinned image
  (`--network host` through a private docker shim; the session's process lacks the `docker` group).

Rust-only tests (no PHP oracle): the restricted-mode policy (every denied construct, every allow-list,
unknown-variant denial, escaping of hostile data), limits, cache bounds and eviction, `DbView`, the
provider, error mapping. Unit tests next to the code; integration tests in `tests/`.

## 6. Parity matrix (parity.toml)

`core` marks the abilities a typical app uses. Expected status at release; every row is covered or diverged.

### wpb/string-blade-compiler 6.0.3

| id | upstream | core | status |
| --- | --- | --- | --- |
| `string.render` | `view(['template' => …], $data)->render()` | yes | covered |
| `string.options.cache-key` | `['cache_key' => …]`; default `md5($template)` | yes | covered |
| `string.options.ttl` | `['secondsTemplateCacheExpires' => …]`, 0 recompiles | yes | covered |
| `string.options.ref-key` | `['templateRefKey' => …]` | | covered (names the template in errors) |
| `string.config.cache-timeout` | `config('blade.secondsTemplateCacheExpires')`, `STRING_BLADE_CACHE_TIMEOUT`, 300 | yes | covered |
| `string.config.autoload-directives` | `config('blade.autoload_custom_directives')`, `STRING_BLADE_AUTOLOAD`, false | | diverged: one setting cannot copy between engines; register on both |
| `string.data.merge` | `$data` over `$mergeData`, over the factory's shared data | yes | covered |
| `string.data.renderables` | a `Renderable` in the data renders in place | | diverged: render it first and pass the markup |
| `string.view.fluent` | `with()`, `withFoo()`, ArrayAccess on the view | | covered (`with` semantics on the template's data) |
| `string.view.name` | `getName()`, `getViewTemplate()` | | covered |
| `string.includes` | `@include`, `@extends` through the application's finder | yes | covered (any `oxblade::Loader`) |
| `string.custom-directives` | directives and extensions on the string compiler | | covered |
| `string.custom-conditions` | `Blade::if` conditions on the string compiler | | covered |
| `string.custom-components` | components on the string compiler | | covered |
| `string.helpers` | any PHP function in a string template | | covered (helpers registered on the engine) |
| `string.composers` | creators and composers run for string views | | covered (`creator`, `composer`) |
| `string.force-recompile` | `setForceTemplateRecompile(true)` | | covered |
| `string.compiler.is-expired` | `isExpired($viewData)` | yes | covered |
| `string.compiler.compile` | `compile($viewData)` writes PHP with `?>` and the PATH comment | | diverged: no PHP is generated |
| `string.compiler.compiled-path` | `getCompiledPath($viewData)` = `sha1(key).php` | | diverged: programs are held in memory under the key |
| `string.compiler.set-view-data` | `setViewData()`, `compile()` with stored data | | diverged: the template is an argument |
| `string.compiler.custom-tags` | `setRawTags`, `setContentTags`, `setEscapeTags` (deprecated) | | diverged: not ported |
| `string.engine.delete-after-render` | `deleteViewCacheAfterRender` (deprecated, unused upstream) | | diverged: nothing is written to disk |
| `string.provider` | `StringBladeServiceProvider` | | covered (`StringBladeServiceProvider`) |
| `string.provider.engine-resolver` | replaces `view`, `view.finder`, `blade.compiler`, the engine resolver (`file`, `php`, `blade`, `stringblade`); `getEngineFromStringKey` | | diverged: the framework's engines are not replaced |
| `string.provider.flush-state` | `flushState()`, `flushStateIfDoneRendering()` | | diverged: oxblade keeps no state between renders |
| `string.file-compiler.force` | the file compiler honours the force switch | | diverged: file views belong to the application's engine |
| `string.facade` | `StringBlade` facade resolves the string compiler | | covered (the `StringBlade` value) |
| `string.php-blocks` | `@php`, `<?php` run PHP | | diverged: oxblade has no PHP; `@code` in trusted mode |
| `string.is-timestamp` | `StringView::is_timestamp()` | | diverged: unrelated to rendering, not ported |
| `string.stale-content` | a reused `cache_key` with new content renders the old template | | diverged: entries are checked against the content digest |

### flynsarmy/db-blade-compiler 9.0.2

| id | upstream | core | status |
| --- | --- | --- | --- |
| `db.render` | `DbView::make($model, $data)->render()` | yes | covered |
| `db.field` | the fourth argument of `make()` and `field()` | yes | covered |
| `db.with` | the inherited `with([...])` | yes | covered |
| `db.config.default-field` | `model_default_field` = `content` | yes | covered |
| `db.config.model-property` | `model_property` = `__db_blade_compiler_content_field` | | diverged: the field is an argument |
| `db.config.cache` | `cache` = false | yes | covered |
| `db.cache.key` | `getCompiledPath($model)` | yes | covered |
| `db.cache.expiry` | `isExpired`: cache off, file missing, `updated_at >= filemtime` | yes | covered |
| `db.stale-content` | new content with an unchanged `updated_at` is not seen | | diverged: digest check |
| `db.compiler` | copies the application compiler's tags, extensions, directives | | covered (register them on the string engine) |
| `db.engine` | `DbBladeCompilerEngine::getContent()` | | covered |
| `db.provider` | config merge, `dbview` singleton, compiler binding, published files | | covered (provider and config); publishing files: diverged |
| `db.facade` | `DbView` facade | | covered (the `StringBlade` value) |
| `db.array-access` | `offsetExists`, `offsetGet`, `offsetSet`, `offsetUnset` | | covered (the data argument) |
| `db.nest` | `nest($key, $view, $data)` | | diverged: render the view first and pass the markup |
| `db.render-callback` | `render(callable $callback)`, state flushing | | diverged |
| `db.gather-data` | shared data merged, Renderables rendered | | covered (shared data); Renderables: diverged |
| `db.missing-field` | a model without the field | | diverged: an error instead of an empty string |

### The port's own additions (documented differences, not upstream abilities)

Restricted mode by default; limits on template size, output and work; digest-validated cache; a bounded cache.

## 7. Security work

- `design/threat-model.md` before the first feature: assets (the application's data, secrets reachable
  through helpers, availability), attackers (an untrusted template author; an attacker who controls data
  values shown by a trusted template), the trust boundary (the policy check on the compiled program),
  the cache (stale content, cross-tenant key reuse, memory), the parser (one compiler for check and run),
  the hidden-API dependency, dependencies (md-5, sha2).
- Fuzz targets (cargo-fuzz, `libfuzzer-sys`, corpus committed under `fuzz/corpus/`):
  - `restricted_mode`: arbitrary bytes as a template with a canary in the data. No panic; any `Ok` output
    does not contain the raw canary, which an escaped echo renders as `&lt;canary&gt;`.
  - `limits`: large, long and deeply nested templates return `Ok` or `Error::Limit` inside libFuzzer's timeout.
  - `cache_keys`: arbitrary model fields and templates produce md5 keys without a panic.
  Each target runs for a fixed time before the release; the result is recorded in the release PR.
- `security_sensitive = true` in `kit.toml`.
- README and docs say it plainly: **a template is code unless it runs in restricted mode; put trusted
  templates behind the same review as code; content from users and requests needs restricted mode.**

## 8. Docs

`docs/`: `index.md`, `getting-started.md`, `security.md` (the two modes, the policy, what restricted
templates can do), `caching.md` (keys, TTL, invalidation), `database-views.md`, `laravel.md` (provider and
config), `migrating-from-php.md` (each PHP call and its equivalent). README per the `readme` skill; the
quick start is `examples/quickstart.rs`, built by CI. API naming, README and docs prose go to Opus for a
draft and are reviewed here.

## 9. Build order

1. `kit new oxblade-string --lang rust --kind port --upstream wpb/string-blade-compiler@6.0.3 --no-laravel
   --security-sensitive`; scaffold commit; repository `bowerbird-si/oxblade-string` (public).
2. Threat model, decision records (0001 restricted by default, 0002 policy on the compiled program,
   0003 digest-validated cache, 0004 the AST dependency), `parity.toml` with every row `planned`.
3. The oracle: Composer project, cases, generator, first fixtures.
4. Core: render path, errors, limits, cache. One real flow end to end (string template with an include).
5. Restricted mode and its tests; fuzz targets.
6. Database views; cache-key and expiry fixtures.
7. Laravel provider and config; example; docs; README.
8. Opus draft of prose; review. `scripts/kit ci`, `scripts/kit parity check`.
9. Release audit: `review-port` audit by Codex `gpt-6.2-sol` (`xhigh`) and a security review by Codex
   `gpt-6.2-astra` (`xhigh`), both read-only delegates; fix every finding; repeat until clean.
10. Release: `kit release --setup --apply`, `release.yml`; first publish with the orchestrator's token;
    trusted publishing only; docs listing; tracker entry to the orchestrator.

## 10. Open questions for the review

1. Is depending on `oxblade::compile::Program::template()` and `oxblade::ast` acceptable until oxblade
   answers 4.1, or should the release wait for a supported API or an engine-level policy?
2. Should the port reproduce PHP's stale-content behaviour under a reused key (as an opt-in), or is the
   documented difference right?
3. Is the default allow-list of restricted mode right: method calls on values yes, function calls only
   by name, request directives denied?
4. Is `StringBlade::render_str` (the engine's one-entry cache) plus the crate's bounded cache the right
   split, or should the crate avoid `Loader::compile` and accept a compile per distinct template?
5. Anything in the matrix that is missing, mislabelled `core`, or should be diverged for another reason?
