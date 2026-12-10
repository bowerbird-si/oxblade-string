//! The code of `docs/cookbook.md` and `docs/home.toml`: CI builds and runs it.

use std::{borrow::Cow, error::Error, time::Duration};

use oxblade::loader::MemoryLoader;
use oxblade_string::{DbTemplate, RestrictedBlade, StringBlade, StringTemplate};

/// A page whose `content` column holds a Blade template.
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

/// A welcome mail held in a string, which includes the application's signature view.
fn welcome_mail() -> Result<String, Box<dyn Error>> {
    let views = MemoryLoader::new().view("signature", "-- {{ team }}");
    let blade = StringBlade::builder(views).build()?;
    let mail = StringTemplate::new("Welcome, {{ name }} @include('signature')")
        .with_cache_key("mails.welcome")
        .with_expires_after(Duration::from_secs(600));
    Ok(blade.render(&mail, &serde_json::json!({ "name": "Ada", "team": "Ox" }))?)
}

/// A page body stored on a model, rendered inside the application's layout.
fn page() -> Result<String, Box<dyn Error>> {
    let views = MemoryLoader::new().view("layouts.app", "<main>@yield('body')</main>");
    let blade = StringBlade::builder(views).build()?;
    let page = Page {
        id: 4,
        content: "@extends('layouts.app') @section('body')<h1>{{ title }}</h1>@endsection".to_owned(),
    };
    Ok(blade.render_db(&page, &serde_json::json!({ "title": "Home" }))?)
}

/// A template its reader wrote, through the restricted engine.
fn reader_template() -> Result<String, Box<dyn Error>> {
    let blade = RestrictedBlade::new();
    let template = "Hello {{ name }}, you have {{ items.count }} items.";
    let data = serde_json::json!({ "name": "<Ada>", "items": { "count": 3 } });
    let html = blade.render_str(template, &data)?;
    // Code is refused, and nothing is rendered.
    assert!(blade.render_str("{!! name !!}", &data).is_err());
    Ok(html)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mail = welcome_mail()?;
    println!("{mail}");
    let page = page()?;
    println!("{page}");
    let reader = reader_template()?;
    println!("{reader}");
    Ok(())
}
