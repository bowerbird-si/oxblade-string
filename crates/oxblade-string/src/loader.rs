//! The loader in front of the application's loader: it serves the string template that is
//! being rendered and hands the engine the program that was compiled for it.

use std::cell::RefCell;
use std::sync::Arc;

use oxblade::compile::Program;
use oxblade::{
    error::{Error, ErrorKind, Result},
    loader::{CompileConfig, Loader, Source},
    span::FileId,
};

/// The view name of a string template. It appears in diagnostics: `at <string>:3:9`.
pub(crate) const ROOT: &str = "<string>";

/// The loader of an engine: the template being rendered first, then the application's loader.
///
/// It is named only in the closure of [`crate::StringBladeBuilder::extend`].
#[derive(Clone, Debug)]
pub struct RootLoader<L> {
    pub(crate) inner: L,
}

impl<L> RootLoader<L> {
    /// The loader given to [`crate::StringBlade::builder`].
    #[must_use]
    pub const fn inner(&self) -> &L {
        &self.inner
    }
}

struct Record {
    text: Arc<str>,
    program: Option<Arc<Program>>,
    served: bool,
}

thread_local! {
    static CURRENT: RefCell<Vec<Record>> = const { RefCell::new(Vec::new()) };
}

/// The string template of one render, visible to the loader for the duration of the guard.
pub(crate) struct Current {
    depth: usize,
}

impl Current {
    pub(crate) fn push(text: Arc<str>, program: Option<Arc<Program>>) -> Self {
        CURRENT.with(|current| {
            let mut records = current.borrow_mut();
            let depth = records.len();
            records.push(Record {
                text,
                program,
                served: false,
            });
            Self { depth }
        })
    }
}

impl Drop for Current {
    fn drop(&mut self) {
        CURRENT.with(|current| current.borrow_mut().truncate(self.depth));
    }
}

impl<L: Loader> Loader for RootLoader<L> {
    fn load(&self, name: &str) -> Result<Source> {
        if name == ROOT {
            return CURRENT.with(|current| {
                current
                    .borrow_mut()
                    .last_mut()
                    .filter(|record| !record.served)
                    .map(|record| {
                        record.served = true;
                        Source::new(ROOT, Arc::clone(&record.text))
                    })
                    .ok_or_else(|| missing())
            });
        }
        self.inner.load(name)
    }

    fn compile_with_config(
        &self,
        source: &Source,
        file: FileId,
        config: &CompileConfig,
        compile: &mut dyn FnMut() -> Result<Program>,
    ) -> Result<Arc<Program>> {
        if source.name == ROOT {
            // The program compiled for this source earlier in the render, if there is one.
            let cached = CURRENT.with(|current| {
                current
                    .borrow()
                    .last()
                    .filter(|record| Arc::ptr_eq(&record.text, &source.text))
                    .and_then(|record| record.program.clone())
            });
            return match cached {
                Some(program) => Ok(program),
                None => compile().map(Arc::new),
            };
        }
        self.inner
            .compile_with_config(source, file, config, compile)
    }
}

fn missing() -> Error {
    Error::new(ErrorKind::Load, "view not found", None)
}
