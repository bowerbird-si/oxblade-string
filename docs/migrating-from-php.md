# Migrating from PHP

Maps every `wpb/string-blade-compiler` and `flynsarmy/db-blade-compiler` call and template construct to oxblade-string.

## Templates

Side by side, rendering a template string with a custom cache key moves cleanly from PHP to Rust:

```php
// PHP (wpb/string-blade-compiler)
$html = view([
    'template' => 'Hello {{ $name }}',
    'cache_key' => 'welcome',
    'secondsTemplateCacheExpires' => 600,
], ['name' => 'Ada'])->render();
```

```rust
// Rust (oxblade-string)
use std::time::Duration;
use oxblade_string::StringTemplate;

let tpl = StringTemplate::new("Hello {{ name }}")
    .with_cache_key("welcome")
    .with_expires_after(Duration::from_secs(600));
let html = blade.render(&tpl, &serde_json::json!({ "name": "Ada" }))?;
```

| PHP | oxblade |
| --- | --- |
| `{{ $name }}` | `{{ name }}` |
| `{{{ $name }}}` | `{{{ name }}}` |
| `{!! $html !!}` | `{!! html !!}`, for a field declared with `render_with_markup` |
| `@if ($a === 1)` | `@if(a == 1)` |
| `@foreach ($items as $item)` | `@foreach(item in items)` |
| `@foreach ($items as $key => $item)` | `@foreach((key, item) in items)` |
| `@for ($i = 0; $i < 3; $i++)` | `@for(i in 0..3)` |
| `@while ($n > 0) {{ $n }} @php $n--; @endphp @endwhile` | `@let(mut n = 2)@while(n > 0){{ n }} @code(n -= 1)@endwhile` |
| `{{ strtoupper($name) }}` | `{{ name.upper() }}` |
| `{{ $loop->iteration }}` | `{{ loop.iteration }}` |
| `@include('view', ['a' => 1])` | `@include('view', { a: 1 })` |
| `@php … @endphp`, `<?php … ?>` | none: a compile error |
| `@if ($items)` | `@if(items.len() > 0)` |
| `@if ($name)` | `@if(name != '' && name != '0')` |

An `@` right after a word character is literal text, in PHP's Blade as in oxblade: write
`x @endsection`, not `x@endsection`.

## wpb/string-blade-compiler

| PHP | Rust |
| --- | --- |
| `view(['template' => $blade], $data)->render()` | `blade.render_str($blade, &data)` |
| `view(['template' => $blade, …], $data)->render()` | `blade.render(&StringTemplate::new($blade)…, &data)` |
| `['cache_key' => $key]` | `StringTemplate::with_cache_key($key)` |
| `['secondsTemplateCacheExpires' => $n]` | `StringTemplate::with_expires_after(Duration::from_secs($n))` |
| `['templateRefKey' => $ref]` | `StringTemplate::with_ref_key($ref)` |
| `config('blade.secondsTemplateCacheExpires')` | `CacheOptions::with_default_expires` |
| `STRING_BLADE_CACHE_TIMEOUT` | `CacheOptions::with_default_expires`, or `STRING_BLADE_CACHE_TIMEOUT` with the Laravel provider |
| `StringBlade::directive($name, $handler)` | `StringBladeBuilder::directive($name, $template)` or `directive_fn` |
| `StringBlade::if($name, $handler)` | `StringBladeBuilder::condition` |
| `StringBlade::extend($callback)` | `StringBladeBuilder::extend`, with oxblade's `prepare_source` or `precompiler` |
| `StringBlade::setForceTemplateRecompile(true)` | `blade.set_force_recompile(true)` |
| `StringView::getViewTemplate()` | `StringTemplate::source()` |
| `StringView::getName()` | `StringTemplate::name()` |
| `View::share('key', $value)` | add the value to the data of each render |
| `$view->with('key', $value)`, `withKey($value)` | add the value to the data |
| `$view->withErrors()`, `renderSections()` | pass errors with `render_with_request`; render a layout the template extends |
| `view(['template' => …], $data, $mergeData)` | merge the data before the call |
| `StringBlade::setContentTags('[[]', ']]')` and the other tag setters | none: the delimiters are fixed |
| `StringView::is_timestamp($value)` | none: a date check unrelated to rendering |
| `StringBlade` facade, `STRING_BLADE_AUTOLOAD` | resolve `StringBlade<FilesystemLoader>` from the container with the `laravel` feature; register directives on the engine's builder |

Three details differ on purpose or by construction:

- Without a `cache_key`, PHP's compiler derives `md5($template)`, but `getCompiledPath()` called
  on view data that has no key generates a random key. Here one content key serves both.
- `STRING_BLADE_AUTOLOAD` makes the string compiler copy the file compiler's directives. On
  Laravel 13.45, with the packages booted in the order the fixtures boot them, that boot fails;
  here a directive is registered on the engine once, and a test shows registrations reach both
  a string and a model field.
- An enabled `@dd` ends the request in PHP. Here it returns an error that holds the dump; it is
  on only when an application turns oxblade's debug directives on.

## flynsarmy/db-blade-compiler

| PHP | Rust |
| --- | --- |
| `DbView::make($model, $data)->render()` | `blade.render_db(&model, &data)` |
| `DbView::make($model, $data, [], 'excerpt')->render()` | `blade.render_db_field(&model, "excerpt", &data)` |
| `DbView::make($model)->field('excerpt')->render()` | `blade.render_db_field(&model, "excerpt", &data)` |
| `DbView::make($model, $data, $mergeData)` | merge the data before the call |
| `config('db-blade-compiler.model_default_field')` | `DbOptions::with_default_field` |
| `config('db-blade-compiler.cache')` | `DbOptions::with_cache` |
| `config('db-blade-compiler.model_property')` | none: the field is an argument |
| `$compiler->getCompiledPath($model)` | `db_cache_key($table, $field, $id)` |
| `$compiler->compile($model)`, `compileString()` | none: nothing is written to disk |
| `$view->nest('key', 'view', $data)` | render the view first and declare its markup with `render_with_markup` |
| `$view->render(fn ($view, $html) => …)` | use the returned string |
| `DbView` facade | resolve `StringBlade<FilesystemLoader>` from the container |

A model implements `DbTemplate`: see [Database templates](database-views.md).

## Service providers

| PHP | Rust |
| --- | --- |
| `StringBladeServiceProvider` | `StringBladeServiceProvider` with the `laravel` feature |
| `DbBladeCompilerServiceProvider` | the same provider, with `StringBladeConfig::with_db` |
| `provides()` (deferred providers) | none: the provider is never deferred |

See [Laravel](laravel.md).

## Every deliberate difference

[`parity.toml`](../parity.toml) lists each ability of the two packages with the tests that
cover it, or the reason it differs. The README's "Differences from PHP" groups the reasons.


A namespace registered before or after Laravel resolves its view factory can be lost when PHP
replaces that factory. Supply the namespace through the Rust engine's loader. Register custom
conditions once on that engine. PHP can render an explicit null source with its own view name.
Use an empty string source to render empty output in Rust. PHP returns a section map from
`renderSections()`. Render a layout with `@extends` and `@yield` to get its complete output here.
For `withErrors()`, put the validation messages in a request context and render with
`render_with_request`.
