//! Quick start: the README shows this program, and CI runs it.
use std::borrow::Cow;

use oxblade::loader::MemoryLoader;
use oxblade_string::{DbTemplate, StringBlade};

/// A row whose `content` column holds a Blade template, PHP's default field.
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

fn main() -> Result<(), oxblade_string::Error> {
    // Templates include views from the loader. Here the loader holds one.
    let blade = StringBlade::builder(MemoryLoader::new().view("signature", "-- {{ team }}")).build()?;

    // PHP: view(['template' => '…'], ['name' => 'Ada'])->render()
    let welcome = blade.render_str(
        "Welcome, {{ name }} @include('signature')",
        &serde_json::json!({ "name": "Ada", "team": "Ox" }),
    )?;

    // PHP: DbView::make($page, ['title' => 'Home'])->render()
    let page = Page {
        id: 4,
        content: "Page {{ title }}".to_owned(),
    };
    let body = blade.render_db(&page, &serde_json::json!({ "title": "Home" }))?;

    println!("{welcome}\n{body}");
    Ok(())
}
