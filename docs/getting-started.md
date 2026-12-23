# Getting started

Install oxblade-string and oxblade, build a reusable `StringBlade` engine and render your first template.

## Install

```shell
cargo add oxblade-string@0.5
cargo add oxblade@0.8
cargo add serde_json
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
between threads. A template it renders is code: render only templates you trust. For a template
from an author you do not trust, use the restricted engine below.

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
the table and key that key the compiled template.

```rust
use std::borrow::Cow;
use oxblade_string::DbTemplate;

struct Page {
    id: i64,
    content: String,
}

impl DbTemplate for Page {
    fn field(&self, name: &str) -> Option<Cow<'_, str>> {
        (name == "content").then_some(Cow::Borrowed(self.content.as_str()))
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

let page = Page { id: 4, content: "Page {{ title }}".to_owned() };
let html = blade.render_db(&page, &json!({ "title": "Home" }))?;
assert_eq!(html, "Page Home");
```

`render_db` renders the default field, `content`; `render_db_field` renders the field you name.
[Database templates](database-views.md) has the details.

## Register what templates may call

A template calls what is registered on its engine, and oxblade's built-ins. Register helpers,
directives, conditions and components on the builder before you build it.

```rust
use std::sync::Arc;
use oxblade::value::Value;

let blade = StringBlade::builder(FilesystemLoader::new("resources/views"))
    .helper(
        "greet",
        Arc::new(|args| {
            let name = args.first().and_then(|value| value.as_str()).unwrap_or("");
            Ok(Value::string(format!("Hi {name}")))
        }),
    )?
    .build()?;
assert_eq!(
    blade.render_str("{{ greet('Ada') }}", &json!({}))?,
    "Hi Ada"
);
```

`extend` takes any other registration oxblade's builder offers: class components, creators and
composers, include aliases, source hooks. [Migrating from PHP](migrating-from-php.md) lists
each PHP call and its equivalent.

## A template you do not trust

`RestrictedBlade` renders a template from an author you do not trust, such as a reader who can
write a field. The template runs as a small, fixed language over the data it is given, and
nothing else.

```rust
use oxblade_string::RestrictedBlade;

let blade = RestrictedBlade::new();
let html = blade.render_str(
    "Hello {{ name }}, you have {{ items.count }} items.",
    &json!({ "name": "<Ada>", "items": { "count": 3 } }),
)?;
assert_eq!(html, "Hello &lt;Ada&gt;, you have 3 items.");

// Code is refused, and nothing is rendered.
assert!(blade.render_str("{!! name !!}", &json!({ "name": "x" })).is_err());
```

Reuse one engine to keep up to eight compiled programs by exact source.
[Security](security.md) lists the language and what the policy refuses. [Caching](caching.md#restricted-templates) explains reuse.

## Errors

A failure is an `oxblade_string::Error`. It names the template by its cache key and reference
key, and a compile or render failure the line and column:

```text
string template 98086dbb020adff3647a3aaeb669d03a: unclosed echo at <string>:2:3
```

Limits are errors too: a template over its size limit, data over its size or depth limit, a
render over its output, iteration or work budget. See [Security](security.md) for the defaults
and [Troubleshooting](troubleshooting.md) for the messages you are most likely to meet.

## Next

[Cookbook](cookbook.md), [Caching](caching.md), [Laravel](laravel.md).
