# Getting started

Add the crate and the oxblade engine to a project, then build one engine and reuse it for every
template you render.

```toml
[dependencies]
oxblade = "0.3.3"
oxblade-string = "0.1"
serde_json = "1"
```

## Build an engine

`StringBlade::builder` takes the loader that templates include views through. `MemoryLoader`
holds views in memory; `FilesystemLoader` reads `.blade.html` files from a directory.

```rust
use oxblade::loader::FilesystemLoader;
use oxblade_string::StringBlade;

let blade = StringBlade::builder(FilesystemLoader::new("resources/views")).build()?;
```

Keep the engine for the life of the application. It caches compiled templates and is shared
between threads.

## Render a string

PHP: `view(['template' => 'Hello {{ $name }}'], ['name' => 'Ada'])->render()`.

```rust
use serde_json::json;

let html = blade.render_str("Hello {{ name }}", &json!({ "name": "<Ada>" }))?;
assert_eq!(html, "Hello &lt;Ada&gt;");
```

The data is a JSON object. `{{ }}` escapes its values. Templates use oxblade's Rust-style
expressions: `{{ name }}` for PHP's `{{ $name }}`, and `@foreach(item in items)` for
`@foreach($items as $item)`.

A template includes views through the loader, like PHP's string view uses the application's
view finder:

```blade
@extends('layouts.app')

@section('body')
    @include('partials.row', { label: 'child' })
@endsection
```

## Render a model field

PHP: `DbView::make($page, ['title' => 'Home'])->render()`.

Implement `DbTemplate` for your model. It tells the engine which field holds the template, and
the table and id that key the compiled template.

```rust
use std::borrow::Cow;
use oxblade_string::DbTemplate;

struct Page {
    id: i64,
    body: String,
}

impl DbTemplate for Page {
    fn field(&self, name: &str) -> Option<Cow<'_, str>> {
        (name == "body").then_some(Cow::Borrowed(self.body.as_str()))
    }

    fn table(&self) -> Cow<'_, str> {
        "pages".into()
    }

    fn id(&self) -> Cow<'_, str> {
        self.id.to_string().into()
    }

    fn updated_at(&self) -> Option<i64> {
        None
    }
}

let page = Page { id: 4, body: "Page {{ title }}".to_owned() };
let html = blade.render_db_field(&page, "body", &json!({ "title": "Home" }))?;
assert_eq!(html, "Page Home");
```

`render_db` renders the default field, `content`. Change it with
`StringBladeBuilder::db_options`. [Database templates](database-views.md) has the details.

## Register what templates may call

A template calls only what is registered on its engine: helpers, directives, conditions and
components. Register them on the builder.

```rust
use oxblade::value::Value;
use std::sync::Arc;

let blade = StringBlade::builder(FilesystemLoader::new("resources/views"))
    .helper("greet", Arc::new(|args| Ok(Value::string(format!("Hi {}", args[0].as_str().unwrap_or(""))))))?
    .build()?;
```

`extend` takes any other registration oxblade's builder offers: class components, creators and
composers, include aliases, source hooks. [Migrating from PHP](migrating-from-php.md) lists
each PHP call and its equivalent.

## Errors

A failure is an `oxblade_string::Error`. It names the template by its cache key and reference
key, and for a compile or render failure the line and column:
string template 0af37feb…: undefined variable or constant missing at <string>:1:5

Limits are errors too: a template over its size limit, data over its size or depth limit, a
render over its output, iteration or work budget. See [Security](security.md) for the defaults.
