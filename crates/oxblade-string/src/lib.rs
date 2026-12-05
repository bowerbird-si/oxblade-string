//! Rust port of wpb/string-blade-compiler: rust port of wpb/string-blade-compiler: render Blade templates from strings and model fields with oxblade.
//!
//! Upstream: <https://github.com/TerrePorter/StringBladeCompiler>
//!
//! ```
//! assert_eq!(oxblade_string::version(), env!("CARGO_PKG_VERSION"));
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// The version of this crate.
///
/// ```
/// assert!(!oxblade_string::version().is_empty());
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
