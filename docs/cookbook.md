# Cookbook

Tested recipes for string mail templates, model-backed page bodies and user-authored templates in `RestrictedBlade`.

Every recipe below is compiled and run by `crates/oxblade-string/examples/guide.rs` in CI.

## A welcome mail held in a string

**Goal.** Render a transactional mail from a template string, with the application's signature
view included, and reuse the compiled template for ten minutes under a key of your own.

```rust
use std::{error::Error, time::Duration};

use oxblade::loader::MemoryLoader;
use oxblade_string::{StringBlade, StringTemplate};

fn welcome_mail() -> Result<String, Box<dyn Error>> {
    // In an application this is a FilesystemLoader over resources/views.
    let views = MemoryLoader::new().view("signature", "-- {{ team }}");
    let blade = StringBlade::builder(views).build()?;
    let mail = StringTemplate::new("Welcome, {{ name }} @include('signature')")
        .with_cache_key("mails.welcome")
        .with_expires_after(Duration::from_secs(600));
    Ok(blade.render(&mail, &serde_json::json!({ "name": "Ada", "team": "Ox" }))?)
}
```

**How it works.** `with_cache_key` names the compiled template, as PHP's `cache_key` does, and
`with_expires_after` overrides the engine's default reuse time for this template. A changed
template is seen at once even under the same key: [Caching](caching.md).

**Pitfall.** `{{ name }}` escapes. A name that may contain markup stays escaped; declare a field
with `render_with_markup` only when you produced its markup yourself.

## A page body stored on a model

**Goal.** Render the `content` column of a page row inside the application's layout, with only
the data you pass in scope.

```rust
use std::{borrow::Cow, error::Error};

use oxblade::loader::MemoryLoader;
use oxblade_string::{DbTemplate, StringBlade};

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

fn page() -> Result<String, Box<dyn Error>> {
    let views = MemoryLoader::new().view("layouts.app", "<main>@yield('body')</main>");
    let blade = StringBlade::builder(views).build()?;
    let page = Page {
        id: 4,
        content: "@extends('layouts.app') @section('body')<h1>{{ title }}</h1>@endsection".to_owned(),
    };
    Ok(blade.render_db(&page, &serde_json::json!({ "title": "Home" }))?)
}
```

**How it works.** `DbTemplate::field` answers for the field the render names; `table` and `id`
give the cache key, PHP's `getCompiledPath`. `@extends` and `@include` resolve through the
engine's loader. See [Database templates](database-views.md).

**Pitfall.** The model's other columns are not variables for the template. Pass everything the
template reads in the data, as PHP's `DbView::make($model, $data)` does.

**Pitfall.** A page body is usually written by someone with access to your editor. That is
code: review who can write it. If readers can write it, render it with the restricted engine.

## A template its reader wrote

**Goal.** Let a user write the text of a notification, with names and counts filled in, without
letting that text run code or print a data value as markup.

```rust
use std::error::Error;

use oxblade_string::RestrictedBlade;

fn reader_template() -> Result<String, Box<dyn Error>> {
    let blade = RestrictedBlade::new();
    let template = "Hello {{ name }}, you have {{ items.count }} items.";
    let data = serde_json::json!({ "name": "<Ada>", "items": { "count": 3 } });
    let html = blade.render_str(template, &data)?;
    // Code is refused, and nothing is rendered.
    assert!(blade.render_str("{!! name !!}", &data).is_err());
    Ok(html)
}
```

**How it works.** The restricted engine admits the template under oxblade's restricted policy
before anything runs: escaped echoes, `@if` and `@foreach` over the data, and a few more forms.
Everything else is an error. [Security](security.md#restricted-mode) lists the language.

**Pitfall.** The user's own literal text is markup. The policy stops code and raw data; it does
not sanitize hostile HTML. Escape or isolate the output if other users see it.
