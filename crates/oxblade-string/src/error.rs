//! Errors of the engine.

use std::fmt;

/// Which limit was exceeded.
///
/// `TemplateBytes`, `DataBytes` and `DataDepth` are checked before a template is parsed.
/// `Render` is one of the engine's budgets: output bytes, loop iterations, collection
/// expansion or view depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LimitKind {
    /// The template source is larger than [`crate::Limits::template_bytes`].
    TemplateBytes,
    /// The data serializes to more than [`crate::Limits::data_bytes`].
    DataBytes,
    /// The data nests deeper than 64 levels.
    DataDepth,
    /// The render exceeded an engine budget.
    Render,
}

/// What failed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// A limit was exceeded.
    Limit(LimitKind),
    /// The template could not be lexed, parsed or compiled. PHP throws a `ViewException`
    /// for a template it cannot compile.
    Compile(oxblade::error::Error),
    /// A view the template includes could not be loaded. PHP: `View [name] not found.`
    Load(oxblade::error::Error),
    /// The template ran and failed, for example on an undefined variable.
    Render(oxblade::error::Error),
    /// The model has no field with that name, or the field is not a string.
    MissingField {
        /// The field that was asked for.
        field: String,
    },
    /// The data is not a JSON object, or a markup entry names a field the data does not have.
    InvalidData(String),
    /// A setting or a registration was refused.
    Config(String),
}

/// The name a failure is reported under.
///
/// Both parts are cut to 64 bytes, at a character boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateLabel {
    /// The cache key in use: the one given, or the key derived from the template.
    pub cache_key: String,
    /// The reference key given with the template, if any.
    pub ref_key: Option<String>,
}

impl TemplateLabel {
    pub(crate) fn new(cache_key: &str, ref_key: Option<&str>) -> Self {
        Self {
            cache_key: bounded(cache_key),
            ref_key: ref_key.map(bounded),
        }
    }
}

/// An error of the engine.
///
/// The oxblade error inside `Compile`, `Load` and `Render` names the view `<string>` and the
/// line and column of the failure, for example `undefined variable or constant \`name\` at <string>:1:4`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Error {
    /// What failed.
    pub kind: ErrorKind,
    /// The template that failed, when one is known.
    pub template: Option<TemplateLabel>,
}

impl Error {
    /// Creates an error without a template.
    pub(crate) fn new(kind: ErrorKind) -> Self {
        Self {
            kind,
            template: None,
        }
    }

    /// Creates a configuration error.
    pub fn config(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Config(message.into()))
    }

    /// Names the template the error belongs to.
    pub(crate) fn with_label(mut self, label: TemplateLabel) -> Self {
        self.template = Some(label);
        self
    }

    /// Whether a limit was exceeded.
    #[must_use]
    pub fn is_limit(&self) -> bool {
        matches!(self.kind, ErrorKind::Limit(_))
    }

    /// The engine's diagnostic, for a compile, load or render failure.
    #[must_use]
    pub fn engine_error(&self) -> Option<&oxblade::error::Error> {
        match &self.kind {
            ErrorKind::Compile(error) | ErrorKind::Load(error) | ErrorKind::Render(error) => {
                Some(error)
            }
            _ => None,
        }
    }

    /// The text of the failure, without the template's name.
    #[must_use]
    pub fn message(&self) -> String {
        match &self.kind {
            ErrorKind::Limit(kind) => match kind {
                LimitKind::TemplateBytes => {
                    "the template is larger than the template size limit".into()
                }
                LimitKind::DataBytes => "the data is larger than the data size limit".into(),
                LimitKind::DataDepth => "the data nests deeper than 64 levels".into(),
                LimitKind::Render => "the render exceeded an engine limit".into(),
            },
            ErrorKind::Compile(error) | ErrorKind::Load(error) | ErrorKind::Render(error) => {
                error.to_string()
            }
            ErrorKind::MissingField { field } => format!("the model has no string field `{field}`"),
            ErrorKind::InvalidData(message) | ErrorKind::Config(message) => message.clone(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(label) = &self.template {
            write!(f, "string template {}: {}", label.cache_key, self.message())?;
            if let Some(ref_key) = &label.ref_key {
                write!(f, " ({ref_key})")?;
            }
            Ok(())
        } else {
            f.write_str(&self.message())
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.kind {
            ErrorKind::Compile(error) | ErrorKind::Load(error) | ErrorKind::Render(error) => {
                Some(error)
            }
            _ => None,
        }
    }
}

impl From<oxblade::error::Error> for Error {
    fn from(error: oxblade::error::Error) -> Self {
        Self::new(match error.kind {
            oxblade::error::ErrorKind::Limit => ErrorKind::Limit(LimitKind::Render),
            oxblade::error::ErrorKind::Load => ErrorKind::Load(error),
            oxblade::error::ErrorKind::Render | oxblade::error::ErrorKind::DebugAbort => {
                ErrorKind::Render(error)
            }
            _ => ErrorKind::Compile(error),
        })
    }
}

impl From<Error> for std::io::Error {
    fn from(error: Error) -> Self {
        std::io::Error::other(error)
    }
}

fn bounded(text: &str) -> String {
    const MAX: usize = 64;
    if text.len() <= MAX {
        return text.to_owned();
    }
    let mut end = MAX;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_cut_at_a_character_boundary() {
        let label = TemplateLabel::new(&"é".repeat(40), Some(&"x".repeat(100)));
        assert_eq!(label.cache_key, "é".repeat(32));
        assert_eq!(label.ref_key.as_deref(), Some("x".repeat(64).as_str()));
    }

    #[test]
    fn engine_errors_keep_their_kind() {
        let error = Error::from(oxblade::error::Error::new(
            oxblade::error::ErrorKind::Limit,
            "render output limit exceeded",
            None,
        ));
        assert_eq!(error.kind, ErrorKind::Limit(LimitKind::Render));
        let error = Error::from(oxblade::error::Error::new(
            oxblade::error::ErrorKind::Parse,
            "unclosed echo at <inline>:1:1",
            None,
        ));
        assert!(error.engine_error().is_some());
        assert_eq!(
            error.to_string(),
            "unclosed echo at <inline>:1:1"
        );
    }
}
