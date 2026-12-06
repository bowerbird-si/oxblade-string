# Database templates

Render a Blade template stored in a model field, as `flynsarmy/db-blade-compiler` does with
`DbView::make($model, $data)->render()`.

## The model

Implement `DbTemplate` for the type that holds the template:

```rust
use std::borrow::Cow;
use oxblade_string::DbTemplate;

struct Page {
    id: i64,
    body: String,
    updated_at: Option<i64>,
}

impl DbTemplate for Page {
    /// PHP: $model->{$column}
    fn field(&self, name: &str) -> Option<Cow<'_, str>> {
        (name == "body").then_some(Cow::Borrowed(self.body.as_str()))
    }

    /// PHP: $model->getTable(). Part of the cache key.
    fn table(&self) -> Cow<'_, str> {
        "pages".into()
    }

    /// PHP: $model->id. Part of the cache key; empty when there is none.
    fn id(&self) -> Cow<'_, str> {
        self.id.to_string().into()
    }

    /// PHP: strtotime($model->updated_at), in seconds since the epoch.
    fn updated_at(&self) -> Option<i64> {
        self.updated_at
    }
}
```

The model knows how its timestamp is stored and in which time zone, so it converts it. PHP
parses the stored string with `strtotime`; that parser is not ported.

## Render

```rust
use serde_json::json;

// render_db renders the default field, `content`.
let html = blade.render_db(&page, &json!({ "title": "Home" }))?;

// render_db_field renders one field: PHP's fourth argument of make(), or field().
let html = blade.render_db_field(&page, "body", &json!({ "title": "Home" }))?;
```

Only the data passed is in scope, as in PHP: the model's other fields, its id and the
application's shared data are not variables for the template.

## Settings

`DbOptions` takes the place of PHP's `config/db-blade-compiler.php`:

| PHP | Here | Default |
| --- | --- | --- |
| `model_default_field` | `DbOptions::with_default_field` | `content` |
| `cache` | `DbOptions::with_cache` | `false` |
| `model_property` | none | |

`model_property` is how PHP passes the field name to the compiler: it writes it on the model.
Here the field is an argument of the render and the model is never written to.

With `cache` on, a compiled template is reused while its content is the same. In PHP the
setting changes only what `isExpired()` reports; `DbView` rewrites its compiled file on every
render either way. [Caching](caching.md) has the rules and the key.

## Differences from PHP

- A field the model does not have is `ErrorKind::MissingField`. PHP renders an empty string and
  notes a deprecation.
- `@include` and `@extends` resolve through the engine's loader. PHP fails with
  `Undefined variable $__env`: it evaluates a database template without a view factory.
- PHP reads the model's id through Eloquent, which casts an auto-incrementing model's key to an
  integer, so `"A-2.0"` becomes `0` in the key. Here the key uses what `DbTemplate::id`
  returns, unchanged.
- `with()`, `ArrayAccess`, `nest()` and `render($callback)` belong to PHP's view object. Pass
  the data as the argument, render a nested view first, and wrap the returned string.
- Nothing is written to disk, so no `storage/app/db-blade-compiler/views` directory has to exist.
