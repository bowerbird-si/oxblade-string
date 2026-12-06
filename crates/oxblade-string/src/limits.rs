//! Resource limits.

use crate::error::{Error, ErrorKind, LimitKind};

/// The deepest the data may nest.
pub const MAX_DATA_DEPTH: usize = 64;

/// Resource limits of one engine.
///
/// Three are checked before a template is parsed: the size of the template and of its data,
/// and how deep the data nests. The rest are the engine's budgets for a render.
///
/// Neither PHP package has limits. They are added here because a template must not be able
/// to take unbounded time or memory.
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
            data_bytes: 1024 * 1024,
            output_bytes: 1024 * 1024,
            iterations: 100_000,
            expansion: 100_000,
            depth: 64,
            work: oxblade::engine::RECOMMENDED_WORK_LIMIT,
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
        "1 MiB"
    );
    limit!(
        output_bytes,
        with_output_bytes,
        output_bytes,
        "output of a render, in bytes",
        "1 MiB"
    );
    limit!(
        iterations,
        with_iterations,
        iterations,
        "number of loop iterations of a render, over all loops",
        "100 000"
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
    limit!(
        work,
        with_work,
        work,
        "evaluation work of a render, in engine operations",
        "oxblade's RECOMMENDED_WORK_LIMIT, 2^30"
    );

    pub(crate) fn exceeded(&self, kind: LimitKind) -> Error {
        Error::new(ErrorKind::Limit(kind))
    }

    /// The engine's budgets for a render.
    pub(crate) fn engine(&self) -> oxblade::engine::Limits {
        oxblade::engine::Limits {
            depth: self.depth,
            output: self.output_bytes,
            iterations: self.iterations,
            expansion: self.expansion,
        }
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
}
