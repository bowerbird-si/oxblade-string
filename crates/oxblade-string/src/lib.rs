//! Rust port of `wpb/string-blade-compiler` and `flynsarmy/db-blade-compiler`: render Blade
//! templates held in strings and model fields with oxblade.
//!
//! Upstream: <https://github.com/TerrePorter/StringBladeCompiler> (MIT) and
//! <https://github.com/Flynsarmy/laravel-db-blade-compiler> (MIT). Their notices are in NOTICE.
//!
//! # A template is code
//!
//! Both PHP packages compile a string to PHP and run it. Here [`StringBlade`] has oxblade
//! compile it to a program the engine runs. Either way, the template decides what is
//! printed and may call what is registered on the engine. **Render only templates you
//! trust.** For templates from authors you do not trust, use [`RestrictedBlade`], which runs
//! a template as a small, fixed language over the data it is given.
//!
//! # Render a string
//!
//! PHP: `view(['template' => 'Hello {{ $name }}'], ['name' => 'Ada'])->render()`.
//!
//! ```
//! use oxblade::loader::MemoryLoader;
//! use oxblade_string::StringBlade;
//!
//! let blade = StringBlade::builder(MemoryLoader::new()).build().unwrap();
//! assert_eq!(
//!     blade.render_str("Hello {{ name }}", &serde_json::json!({ "name": "Ada" })).unwrap(),
//!     "Hello Ada"
//! );
//! ```
//!
//! # Render a model field
//!
//! PHP: `DbView::make($page, ['name' => 'Ada'])->render()`.
//!
//! ```
//! use std::borrow::Cow;
//! use oxblade::loader::MemoryLoader;
//! use oxblade_string::{DbTemplate, StringBlade};
//!
//! struct Page {
//!     content: String,
//! }
//!
//! impl DbTemplate for Page {
//!     fn field(&self, name: &str) -> Option<Cow<'_, str>> {
//!         (name == "content").then(|| Cow::Borrowed(self.content.as_str()))
//!     }
//!     fn table(&self) -> Cow<'_, str> { "pages".into() }
//!     fn id(&self) -> Cow<'_, str> { "4".into() }
//!     fn updated_at(&self) -> Option<i64> { None }
//! }
//!
//! let page = Page { content: "Hello {{ name }}".to_owned() };
//! let blade = StringBlade::builder(MemoryLoader::new()).build().unwrap();
//! assert_eq!(blade.render_db(&page, &serde_json::json!({ "name": "Ada" })).unwrap(), "Hello Ada");
//! ```
//!
//! Community package, not affiliated with Laravel.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod cache;
mod data;
pub mod db;
mod engine;
pub mod error;
mod limits;
pub mod loader;
mod request;
mod restricted;
mod template;

#[cfg(feature = "laravel")]
pub mod laravel;

pub use cache::{CacheOptions, Clock, StepClock, SystemClock};
pub use data::Markup;
pub use db::{DbOptions, DbTemplate, db_cache_key};
pub use engine::{StandaloneBlade, StringBlade, StringBladeBuilder};
pub use error::{Error, ErrorKind, LimitKind, TemplateLabel};
pub use limits::Limits;
pub use restricted::RestrictedBlade;
pub use template::StringTemplate;

/// The version of this crate.
///
/// ```
/// assert_eq!(oxblade_string::version(), env!("CARGO_PKG_VERSION"));
/// ```
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_set() {
        assert_eq!(super::version(), env!("CARGO_PKG_VERSION"));
    }
}

#[cfg(all(doctest, feature = "laravel"))]
#[doc = include_str!("../../../docs/laravel.md")]
mod laravel_guide {}
