//! The loader in front of the application's loader. It serves the string template that is
//! being rendered, and it is where that template's compiled program is reused or compiled:
//! the engine asks its loader for the program of every view it renders.

use std::{cell::RefCell, sync::Arc};

use oxblade::compile::Program;
use oxblade::{
    error::{Error, ErrorKind, Result},
    loader::{CompileConfig, Loader, Source},
    span::{FileId, SourceMap},
};

use crate::engine::{Plan, Shared};

/// The view name of a string template. It appears in diagnostics: `at <string>:3:9`.
pub(crate) const ROOT: &str = "<string>";

/// The loader of an engine: the template being rendered first, then the application's loader.
///
/// It is named only in the closure of [`crate::StringBladeBuilder::extend`].
pub struct RootLoader<L> {
    pub(crate) inner: L,
    pub(crate) shared: Arc<Shared>,
}

impl<L> RootLoader<L> {
    /// The loader given to [`crate::StringBlade::builder`].
    #[must_use]
    pub const fn inner(&self) -> &L {
        &self.inner
    }
}

/// The render in progress on this thread, as its loader sees it.
pub(crate) struct Record {
    /// The template as it was given.
    pub(crate) text: Arc<str>,
    /// Its key and reuse rule.
    pub(crate) plan: Plan,
    served: bool,
    /// The generation of the cache entry this render reused or stored.
    pub(crate) generation: Option<u64>,
}

thread_local! {
    static CURRENT: RefCell<Vec<Record>> = const { RefCell::new(Vec::new()) };
}

/// The string template of one render, visible to the loader for the duration of the guard.
pub(crate) struct Current {
    depth: usize,
}

impl Current {
    /// Registers the plan's template as the one the engine loads under [`ROOT`].
    pub(crate) fn push(plan: Plan) -> Self {
        CURRENT.with(|current| {
            let mut records = current.borrow_mut();
            let depth = records.len();
            records.push(Record {
                text: Arc::clone(&plan.source),
                plan,
                served: false,
                generation: None,
            });
            Self { depth }
        })
    }

    /// The generation of the cache entry this render reused or stored, if any.
    pub(crate) fn generation(&self) -> Option<u64> {
        CURRENT.with(|current| current.borrow()[self.depth].generation)
    }
}

impl Drop for Current {
    fn drop(&mut self) {
        CURRENT.with(|current| current.borrow_mut().truncate(self.depth));
    }
}

impl<L: Loader> Loader for RootLoader<L> {
    fn load(&self, name: &str) -> Result<Source> {
        if name != ROOT {
            return self.inner.load(name);
        }
        CURRENT.with(|current| {
            let mut records = current.borrow_mut();
            records
                .last_mut()
                .filter(|record| !record.served)
                .map(|record| {
                    // Served once: a template cannot include the template being rendered.
                    record.served = true;
                    Source::new(ROOT, Arc::clone(&record.text))
                })
                .ok_or_else(missing)
        })
    }

    fn find(&self, name: &str) -> Result<Option<Source>> {
        // The template being rendered is not a view a template can include.
        if name == ROOT {
            return Ok(None);
        }
        self.inner.find(name)
    }

    fn find_component(&self, name: &str) -> Result<Option<Source>> {
        self.inner.find_component(name)
    }

    fn diagnose(&self, error: &Error, sources: &SourceMap) {
        self.inner.diagnose(error, sources)
    }

    fn compile_with_config(
        &self,
        source: &Source,
        file: FileId,
        config: &CompileConfig,
        compile: &mut dyn FnMut() -> Result<Program>,
    ) -> Result<Arc<Program>> {
        if source.name != ROOT {
            return self.inner.compile_with_config(source, file, config, compile);
        }
        CURRENT.with(|current| {
            let mut records = current.borrow_mut();
            match records.last_mut() {
                Some(record) => self.shared.compile_root(record, &source.text, compile),
                // A program for the root name asked for outside a render of this crate.
                None => compile().map(Arc::new),
            }
        })
    }
}

fn missing() -> Error {
    Error::new(ErrorKind::Load, "view not found", None)
}
