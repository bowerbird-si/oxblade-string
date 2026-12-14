//! Resource limits.

use crate::error::{Error, ErrorKind, LimitKind};

/// The deepest the data may nest.
pub const MAX_DATA_DEPTH: usize = 64;

/// The evaluation work one render may do, in oxblade's work units.
///
/// An eighth of oxblade's own default. [`Limits`] says what the limits are for.
pub const DEFAULT_WORK: usize = 1 << 27;

/// Resource limits of one engine.
///
/// Source and input caps are checked before parsing, including view data and request facts.
/// The rest are the engine's budgets for a render: output,
/// loop iterations, collection size, depth of nested views, and evaluation work.
///
/// The iteration limit and the work limit bound the time a render can take. A loop that
/// compares large values on every iteration spends work by the length of what it compares,
/// so the work limit is the one that stops it: 2^27 engine operations by default, an eighth
/// of oxblade's default. The measurements are in this package's `docs/security.md`.
///
///
/// ```
/// use oxblade_string::Limits;
///
/// let limits = Limits::default().with_template_bytes(4096).unwrap();
/// assert_eq!(limits.template_bytes(), 4096);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    template_bytes: usize,
    data_bytes: usize,
    request_bytes: usize,
    included_view_bytes: usize,
    output_bytes: usize,
    iterations: usize,
    expansion: usize,
    depth: usize,
    work: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            template_bytes: 256 * 1024,
            data_bytes: 256 * 1024,
            request_bytes: 256 * 1024,
            included_view_bytes: 256 * 1024,
            output_bytes: 1024 * 1024,
            iterations: 20_000,
            expansion: 100_000,
            depth: 64,
            work: DEFAULT_WORK,
        }
    }
}

macro_rules! limit {
    ($get:ident, $set:ident, $field:ident, $what:literal, $default:literal) => {
        #[doc = concat!("The largest ", $what, ". Default: ", $default, ".")]
        #[must_use]
        pub const fn $get(&self) -> usize {
            self.$field
        }

        #[doc = concat!("Sets ", $what, ". Zero is refused.")]
        pub fn $set(self, value: usize) -> Result<Self, Error> {
            if value == 0 {
                return Err(Error::config(concat!($what, " cannot be zero")));
            }
            Ok(Self {
                $field: value,
                ..self
            })
        }
    };
}

impl Limits {
    limit!(
        template_bytes,
        with_template_bytes,
        template_bytes,
        "template source, in bytes",
        "256 KiB"
    );
    limit!(
        data_bytes,
        with_data_bytes,
        data_bytes,
        "data, measured as its JSON form, in bytes",
        "256 KiB"
    );
    limit!(
        request_bytes,
        with_request_bytes,
        request_bytes,
        "request payload, including map keys and nested values, in bytes",
        "256 KiB"
    );
    limit!(
        included_view_bytes,
        with_included_view_bytes,
        included_view_bytes,
        "source of each included view, in bytes",
        "256 KiB"
    );
    limit!(
        output_bytes,
        with_output_bytes,
        output_bytes,
        "output of a render including nested views, in bytes",
        "1 MiB"
    );
    limit!(
        iterations,
        with_iterations,
        iterations,
        "number of loop iterations of a render, over all loops",
        "20 000"
    );
    limit!(
        expansion,
        with_expansion,
        expansion,
        "number of items in a collection during a render",
        "100 000"
    );
    limit!(
        depth,
        with_depth,
        depth,
        "depth of nested views of a render",
        "64"
    );

    /// The evaluation work of one render, in engine operations. Default: 2^27.
    #[must_use]
    pub const fn work(&self) -> usize {
        self.work
    }

    /// Sets the evaluation work of one render. Zero is refused, and so is
    /// `usize::MAX`: oxblade reads it as unlimited work, and a render here is
    /// always bounded.
    pub fn with_work(self, value: usize) -> Result<Self, Error> {
        if value == 0 {
            return Err(Error::config("the evaluation work of a render cannot be zero"));
        }
        if value == oxblade::engine::UNLIMITED_WORK_LIMIT {
            return Err(Error::config(
                "the evaluation work of a render cannot be usize::MAX, oxblade's unlimited",
            ));
        }
        Ok(Self { work: value, ..self })
    }

    pub(crate) fn exceeded(&self, kind: LimitKind) -> Error {
        Error::new(ErrorKind::Limit(kind))
    }

    /// The engine's budgets for a render.
    pub(crate) fn engine(&self) -> oxblade::engine::Limits {
        oxblade::engine::Limits::new()
            .with_depth(self.depth)
            .with_output(self.output_bytes)
            .with_iterations(self.iterations)
            .with_expansion(self.expansion)
            .with_work(self.work)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_not_zero() {
        let limits = Limits::default();
        assert!(limits.template_bytes() > 0);
        assert!(limits.data_bytes() > 0);
        assert!(limits.iterations() > 0);
        assert_eq!(limits.engine().output, limits.output_bytes());
        assert_eq!(limits.engine().work, limits.work());
    }

    #[test]
    fn zero_is_refused_and_other_values_stick() {
        let error = Limits::default().with_template_bytes(0).unwrap_err();
        assert!(matches!(error.kind, crate::error::ErrorKind::Config(_)));
        let limits = Limits::default()
            .with_template_bytes(10)
            .unwrap()
            .with_depth(3)
            .unwrap();
        assert_eq!((limits.template_bytes(), limits.depth()), (10, 3));
        assert_eq!(limits.data_bytes(), Limits::default().data_bytes());
    }

    #[test]
    fn request_and_include_caps_have_safe_configurable_defaults() {
        let defaults = Limits::default();
        assert_eq!(defaults.request_bytes(), 256 * 1024);
        assert_eq!(defaults.included_view_bytes(), 256 * 1024);
        assert!(defaults.with_request_bytes(0).is_err());
        assert!(defaults.with_included_view_bytes(0).is_err());
        let limits = defaults
            .with_request_bytes(12)
            .unwrap()
            .with_included_view_bytes(34)
            .unwrap();
        assert_eq!((limits.request_bytes(), limits.included_view_bytes()), (12, 34));
    }

    #[test]
    fn unlimited_work_is_refused() {
        let error = Limits::default()
            .with_work(oxblade::engine::UNLIMITED_WORK_LIMIT)
            .unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Config(_)));
        let error = Limits::default().with_work(0).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Config(_)));
        let limits = Limits::default().with_work(1 << 20).unwrap();
        assert_eq!(limits.work(), 1 << 20);
        assert_eq!(limits.engine().work, 1 << 20);
    }
}
