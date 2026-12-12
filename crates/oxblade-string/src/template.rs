//! A Blade template held in memory.

use std::sync::Arc;
use std::time::Duration;

use md5::{Digest, Md5};

/// A Blade template held in memory, with the options of the array PHP passes to `view()`.
///
/// `wpb/string-blade-compiler` reads `template`, `cache_key`, `secondsTemplateCacheExpires`
/// and `templateRefKey` from that array. Each has a method here.
///
/// ```
/// use std::time::Duration;
/// use oxblade_string::StringTemplate;
///
/// let template = StringTemplate::new("Hello {{ name }}")
///     .with_cache_key("greeting")
///     .with_expires_after(Duration::from_secs(600))
///     .with_ref_key("EmailController: welcome");
/// assert_eq!(template.source(), "Hello {{ name }}");
/// assert_eq!(template.cache_key(), Some("greeting"));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StringTemplate {
    source: Arc<str>,
    cache_key: Option<Arc<str>>,
    expires_after: Option<Duration>,
    ref_key: Option<Arc<str>>,
}

impl StringTemplate {
    /// Creates a template from its source.
    pub fn new(source: impl Into<Arc<str>>) -> Self {
        Self {
            source: source.into(),
            cache_key: None,
            expires_after: None,
            ref_key: None,
        }
    }

    /// Sets the cache key. PHP: `cache_key`.
    ///
    /// Without a key, one is derived from the template: see [`Self::effective_cache_key`].
    #[must_use]
    pub fn with_cache_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.cache_key = Some(key.into());
        self
    }

    /// Sets how long a compiled template may be reused. PHP: `secondsTemplateCacheExpires`.
    ///
    /// Zero means the template is compiled every time the engine asks the loader.
    /// See [oxblade's unchanged-program shortcut](https://oss.bowerbird.si/oxblade-string/caching/#oxblades-own-program).
    /// Without a value, the engine's
    /// default applies ([`crate::CacheOptions::default_expires`]). PHP takes whole seconds
    /// and here the comparison is in whole seconds too.
    #[must_use]
    pub fn with_expires_after(mut self, ttl: Duration) -> Self {
        self.expires_after = Some(ttl);
        self
    }

    /// Sets a name for the template that appears in error messages. PHP: `templateRefKey`.
    ///
    /// PHP writes it into the compiled file; here nothing is written and the key only labels
    /// failures.
    #[must_use]
    pub fn with_ref_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.ref_key = Some(key.into());
        self
    }

    /// The template source.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The template source, shared with the render that uses it.
    #[must_use]
    pub(crate) fn source_arc(&self) -> Arc<str> {
        Arc::clone(&self.source)
    }

    /// The cache key given, if any.
    #[must_use]
    pub fn cache_key(&self) -> Option<&str> {
        self.cache_key.as_deref()
    }

    /// The reuse time given, if any.
    #[must_use]
    pub fn expires_after(&self) -> Option<Duration> {
        self.expires_after
    }

    /// The reference key given, if any.
    #[must_use]
    pub fn ref_key(&self) -> Option<&str> {
        self.ref_key.as_deref()
    }

    /// The key the compiled template is stored under.
    ///
    /// It is the key given, or else the key PHP derives: `md5($template)`, or
    /// `md5('_empty_template_')` for a template PHP's `empty()` holds, which here is an
    /// empty source or `"0"`.
    #[must_use]
    pub fn effective_cache_key(&self) -> String {
        match &self.cache_key {
            Some(key) => key.to_string(),
            None if is_empty_template(&self.source) => md5_hex("_empty_template_"),
            None => md5_hex(&self.source),
        }
    }

    /// The view's name. PHP: `StringView::getName()`, which is `md5($template)`.
    #[must_use]
    pub fn name(&self) -> String {
        md5_hex(&self.source)
    }
}

/// PHP's `empty()` on the template, for the values a string can take.
fn is_empty_template(source: &str) -> bool {
    source.is_empty() || source == "0"
}

/// The MD5 of a text, as PHP's `md5()` writes it: 32 lower-case hex characters.
///
/// MD5 only reproduces PHP's key strings. It is not used for anything that needs a
/// secure hash.
pub(crate) fn md5_hex(text: &str) -> String {
    digest_hex(&Md5::digest(text.as_bytes()))
}

pub(crate) fn digest_hex(digest: &[u8]) -> String {
    let mut hex = String::with_capacity(32);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_match_php() {
        // PHP: md5('Hi {{ $name }}') and md5('_empty_template_'), measured with Laravel 13.45.
        assert_eq!(
            StringTemplate::new("Hi {{ $name }}").effective_cache_key(),
            "f92365e75fd8163c8bcd82ee0914e251"
        );
        assert_eq!(
            StringTemplate::new("").effective_cache_key(),
            "78c97d68dd7a50511e8566d6b43287eb"
        );
        assert_eq!(
            StringTemplate::new("0").effective_cache_key(),
            "78c97d68dd7a50511e8566d6b43287eb"
        );
        // The name is md5 of the source, also for an empty one.
        assert_eq!(StringTemplate::new("").name(), "d41d8cd98f00b204e9800998ecf8427e");
        // PHP: getViewTemplate() returns the template as it was given.
        assert_eq!(StringTemplate::new("Hi {{ $name }}").source(), "Hi {{ $name }}");
        assert_eq!(
            StringTemplate::new("x").with_cache_key("k").effective_cache_key(),
            "k"
        );
    }

    #[test]
    fn md5_handles_multibyte_text() {
        assert_eq!(md5_hex("é"), "66ddcd97cfdeabb2f6fb8a999b4bc76f");
    }
}
