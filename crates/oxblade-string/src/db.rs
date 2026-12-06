//! Templates stored in a model field. PHP: `flynsarmy/db-blade-compiler`.

use std::borrow::Cow;

use crate::{error::Error, template::md5_hex};

/// A model row with a Blade template in one of its fields.
///
/// PHP passes an Eloquent model to `DbView::make($model, ...)`. Implement this for your model
/// to render a template it holds:
///
/// ```
/// use std::borrow::Cow;
/// use oxblade_string::{DbTemplate, StringBlade, db_cache_key};
///
/// struct Page {
///     id: i64,
///     content: String,
/// }
///
/// impl DbTemplate for Page {
///     fn field(&self, name: &str) -> Option<Cow<'_, str>> {
///         (name == "content").then(|| Cow::Borrowed(self.content.as_str()))
///     }
///
///     fn table(&self) -> Cow<'_, str> {
///         Cow::Borrowed("templates")
///     }
///
///     fn id(&self) -> Cow<'_, str> {
///         Cow::Owned(self.id.to_string())
///     }
///
///     fn updated_at(&self) -> Option<i64> {
///         None
///     }
/// }
///
/// let page = Page { id: 4, content: "Hello {{ name }}".to_owned() };
/// let blade = StringBlade::builder(oxblade::loader::MemoryLoader::new()).build().unwrap();
/// let html = blade.render_db(&page, &serde_json::json!({ "name": "Ada" })).unwrap();
/// assert_eq!(html, "Hello Ada");
/// // PHP: DbBladeCompiler::getCompiledPath($model) is md5('db_templates_content_4').
/// assert_eq!(db_cache_key(&page.table(), "content", &page.id()), "55c8e33b9b273e71dbd28f9918bb99b2");
/// ```
pub trait DbTemplate {
    /// The content of a field. PHP: `$model->{$column}`.
    ///
    /// Return `None` when the model has no such field.
    fn field(&self, name: &str) -> Option<Cow<'_, str>>;

    /// The table's name. PHP: `$model->getTable()`. Part of the cache key.
    fn table(&self) -> Cow<'_, str>;

    /// The model's `id`. PHP: `$model->id`. Part of the cache key; empty when there is none.
    fn id(&self) -> Cow<'_, str>;

    /// When the row was last updated, in seconds since the Unix epoch.
    ///
    /// PHP: `strtotime($model->updated_at)`. The model knows how its timestamp is stored and
    /// in which time zone, so the conversion is its job. `None` when the model has no such
    /// column.
    fn updated_at(&self) -> Option<i64>;
}

/// The settings of PHP's `config/db-blade-compiler.php`.
///
/// ```
/// use oxblade_string::DbOptions;
///
/// let options = DbOptions::default().with_default_field("body").unwrap().with_cache(true);
/// assert_eq!(options.default_field(), "body");
/// assert!(options.cache());
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DbOptions {
    default_field: String,
    cache: bool,
}

impl Default for DbOptions {
    fn default() -> Self {
        Self {
            default_field: "content".to_owned(),
            cache: false,
        }
    }
}

impl DbOptions {
    /// The field rendered when none is named. Default: `content`. PHP: `model_default_field`.
    #[must_use]
    pub fn default_field(&self) -> &str {
        &self.default_field
    }

    /// Whether the compiled-template cache is used for database templates. Default: `false`.
    /// PHP: `cache`.
    ///
    /// In PHP the setting changes only what `isExpired()` reports: `DbView` recompiles on
    /// every render either way. Here a compiled template is reused while its content is the
    /// same, whatever the setting.
    #[must_use]
    pub const fn cache(&self) -> bool {
        self.cache
    }

    /// Sets the field rendered when none is named. An empty name is refused.
    pub fn with_default_field(self, field: impl Into<String>) -> Result<Self, Error> {
        let field = field.into();
        if field.is_empty() {
            return Err(Error::config("the default field cannot be empty"));
        }
        Ok(Self {
            default_field: field,
            ..self
        })
    }

    /// Sets whether the compiled-template cache is used for database templates.
    #[must_use]
    pub fn with_cache(self, cache: bool) -> Self {
        Self { cache, ..self }
    }
}

/// The key a database template is stored under.
///
/// PHP: `getCompiledPath($model)`, which is
/// `md5(strtolower(str_replace(['-', '.'], '_', 'db_' . $table . '_' . $field . '_' . $id)))`.
/// PHP writes a compiled file of that name; here the key only names the cached template.
///
/// The third argument is PHP's `$model->id`.
///
/// ```
/// assert_eq!(
///     oxblade_string::db_cache_key("templates", "content", "4"),
///     "55c8e33b9b273e71dbd28f9918bb99b2"
/// );
/// ```
#[must_use]
pub fn db_cache_key(table: &str, field: &str, id: &str) -> String {
    let path = format!("db_{table}_{field}_{id}");
    md5_hex(&path.to_lowercase().replace(['-', '.'], "_"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_match_php() {
        // Measured with Laravel 13.45 and db-blade-compiler v9.0.2.
        assert_eq!(
            db_cache_key("templates", "content", "4"),
            "55c8e33b9b273e71dbd28f9918bb99b2"
        );
        // No id: PHP concatenates null as an empty string.
        assert_eq!(
            db_cache_key("templates", "body", ""),
            "a3a20a3581aac21e53d7d516a53e4aa8"
        );
        // Upper case, a hyphen and a dot.
        assert_eq!(
            db_cache_key("My-Table.Sub", "body", "a.b"),
            "4e4e5b07b0ca089fe7b209ce06afa272"
        );
        // A different field is a different key.
        assert_ne!(
            db_cache_key("templates", "excerpt", "4"),
            db_cache_key("templates", "content", "4")
        );
    }

    #[test]
    fn options_refuse_an_empty_field() {
        assert!(DbOptions::default().with_default_field("").is_err());
        assert_eq!(DbOptions::default().default_field(), "content");
        assert!(!DbOptions::default().cache());
    }
}
