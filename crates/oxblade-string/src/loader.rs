//! The loader in front of the application's loader. It serves the string template that is
//! being rendered, and it is where that template's compiled program is reused or compiled:
//! the engine asks its loader for the program of every view it renders.

use std::{
    cell::{Cell, RefCell},
    sync::{Arc, Mutex, MutexGuard, PoisonError, atomic::Ordering},
};

use oxblade::compile::Program;
use oxblade::{
    engine::RenderBudget,
    error::{Error, ErrorKind, Result},
    loader::{CompileConfig, Loader, Source},
    span::{FileId, SourceMap},
};

use crate::{
    cache::{Found, Identity},
    engine::{Plan, Shared},
};

/// The view name of a string template. It appears in diagnostics: `at <string>:3:9`.
pub(crate) const ROOT: &str = "<string>";

pub(crate) const INCLUDED_VIEW_LIMIT: &str = "included view exceeds the source size limit";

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
    included_view_bytes: usize,
    /// The generation of the cache entry this render reused or stored.
    pub(crate) generation: Option<u64>,
}

thread_local! {
    static CURRENT: RefCell<Vec<Record>> = const { RefCell::new(Vec::new()) };
    /// How many compiles this thread is inside. A compile can start another: a callback the
    /// engine's compiler runs may render on this thread, on this engine or on another.
    static COMPILING: Cell<usize> = const { Cell::new(0) };
}

/// Held while the engine's compiler turns a string template into a program, in every engine
/// of the process.
static COMPILE_LOCK: Mutex<()> = Mutex::new(());

/// The string template of one render, visible to the loader for the duration of the guard.
pub(crate) struct Current {
    depth: usize,
}

impl Current {
    /// Registers the plan's template as the one the engine loads under [`ROOT`].
    pub(crate) fn push(plan: Plan, included_view_bytes: usize) -> Self {
        CURRENT.with(|current| {
            let mut records = current.borrow_mut();
            let depth = records.len();
            records.push(Record {
                text: Arc::clone(&plan.source),
                plan,
                served: false,
                included_view_bytes,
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

/// A compile in progress on this thread.
struct Compiling {
    /// The compile lock, unless this thread already holds it.
    _lock: Option<MutexGuard<'static, ()>>,
}

impl Drop for Compiling {
    fn drop(&mut self) {
        COMPILING.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

#[cfg(test)]
static ON_COMPILE_CONTENTION: Mutex<Option<(std::thread::ThreadId, std::sync::mpsc::Sender<()>)>> =
    Mutex::new(None);

fn acquire_compile_lock() -> MutexGuard<'static, ()> {
    #[cfg(test)]
    {
        match COMPILE_LOCK.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                let mut slot = ON_COMPILE_CONTENTION
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if slot
                    .as_ref()
                    .is_some_and(|(tid, _)| *tid == std::thread::current().id())
                    && let Some((_, tx)) = slot.take()
                {
                    let _ = tx.send(());
                }
                drop(slot);
                COMPILE_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
            }
        }
    }
    #[cfg(not(test))]
    {
        COMPILE_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Enters a compile: takes the compile lock unless this thread is inside a compile already.
/// A compile that starts inside another, from a callback that renders on the same engine or
/// on another one, is already inside the lock.
fn enter_compile() -> Compiling {
    let held = COMPILING.with(|depth| {
        let held = depth.get() > 0;
        depth.set(depth.get() + 1);
        held
    });
    Compiling {
        _lock: (!held).then(acquire_compile_lock),
    }
}

impl Shared {
    /// The program the engine renders for the template of the render in progress: the
    /// key's entry when the plan's rule admits it for this content, else one compile.
    ///
    /// `prepared` is what the engine hands the compiler: the template, with the engine's
    /// source hooks and template directives applied. The engine reaches this through its
    /// loader on every path it compiles a view by, so this is the one place a string
    /// template is compiled or reused by this crate.
    ///
    /// No record is borrowed while the compiler runs: the engine's compiler may call back
    /// into this crate on the same thread, from an echo-source transform that renders.
    fn compile_root(
        &self,
        index: usize,
        prepared: &str,
        file: FileId,
        config: &CompileConfig,
        compile: &mut dyn FnMut() -> Result<Program>,
    ) -> Result<Arc<Program>> {
        // What the render needs from its record, copied, so that nothing is held.
        let (text, key, now) = CURRENT.with(|current| {
            let records = current.borrow();
            let record = &records[index];
            (Arc::clone(&record.text), record.plan.key.clone(), record.plan.now)
        });
        let identity = Identity::new(&text, prepared, file, config);
        if let Some(program) = self.reusable(index, &identity, now) {
            return Ok(program);
        }
        // One string template at a time is turned into a program, in every engine of the
        // process, so concurrent renders cannot multiply that work. The lock is held until
        // the program is stored, so a render that waited for it finds it.
        let compiling = enter_compile();
        // Another render may have stored this content under the key meanwhile.
        if let Some(program) = self.reusable(index, &identity, now) {
            return Ok(program);
        }
        let program = Arc::new(compile()?);
        self.compiles.fetch_add(1, Ordering::Relaxed);
        let generation = self.cache.insert(
            &key,
            identity,
            prepared.len().max(text.len()),
            Arc::clone(&program),
            now,
        );
        CURRENT.with(|current| current.borrow_mut()[index].generation = generation);
        drop(compiling);
        Ok(program)
    }

    /// The key's program for this content, when the plan's rule lets this render reuse it.
    /// Runs no application code, so it holds the record's borrow throughout.
    fn reusable(&self, index: usize, identity: &Identity, now: u64) -> Option<Arc<Program>> {
        CURRENT.with(|current| {
            let mut records = current.borrow_mut();
            let record = &mut records[index];
            let found = self.cache.find(&record.plan.key, identity);
            let Found::Same(reused) = found else {
                return None;
            };
            if (record.plan.expired)(Found::Same(reused.clone()), now) {
                return None;
            }
            record.generation = Some(reused.generation);
            Some(reused.program)
        })
    }
}

impl<L: Loader> Loader for RootLoader<L> {
    fn load(&self, name: &str) -> Result<Source> {
        if name != ROOT {
            return check_view(self.inner.load(name)?);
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

    fn load_entry(&self, name: &str) -> Result<Source> {
        if name == ROOT {
            self.load(name)
        } else {
            check_view(self.inner.load_entry(name)?)
        }
    }

    fn region_root_lookup(&self, name: &str) -> bool {
        name != ROOT && self.inner.region_root_lookup(name)
    }

    fn region_source_uses_root_lookup(&self, name: &str, source: &Source) -> bool {
        name != ROOT && self.inner.region_source_uses_root_lookup(name, source)
    }

    fn load_region_source(&self, name: &str, root_lookup: bool) -> Result<Source> {
        if name == ROOT {
            Err(missing())
        } else {
            check_view(self.inner.load_region_source(name, root_lookup)?)
        }
    }

    fn load_region_source_bounded(
        &self,
        name: &str,
        root_lookup: bool,
        budget: &RenderBudget,
    ) -> Result<Source> {
        if name == ROOT {
            Err(missing())
        } else {
            check_view(self.inner.load_region_source_bounded(name, root_lookup, budget)?)
        }
    }

    fn marker_view_exists(&self, name: &str) -> bool {
        name != ROOT && self.inner.marker_view_exists(name)
    }

    fn marker_anonymous_path_view(&self, tag: &str) -> Option<String> {
        self.inner
            .marker_anonymous_path_view(tag)
            .filter(|name| name != ROOT)
    }

    fn find(&self, name: &str) -> Result<Option<Source>> {
        // The template being rendered is not a view a template can include.
        if name == ROOT {
            return Ok(None);
        }
        self.inner.find(name)?.map(check_view).transpose()
    }

    fn find_component(&self, name: &str) -> Result<Option<Source>> {
        self.inner.find_component(name)?.map(check_view).transpose()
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
        // The render in progress is the innermost record. It is addressed by index, and
        // nothing of it is held while the compiler runs.
        let index = CURRENT.with(|current| current.borrow().len().checked_sub(1));
        match index {
            Some(index) => self
                .shared
                .compile_root(index, &source.text, file, config, compile),
            // A program for the root name asked for outside a render of this crate.
            None => compile().map(Arc::new),
        }
    }
}

fn check_view(source: Source) -> Result<Source> {
    let oversized = CURRENT.with(|current| {
        current
            .borrow()
            .last()
            .is_some_and(|record| source.text.len() > record.included_view_bytes)
    });
    if oversized {
        return Err(Error::new(ErrorKind::Limit, INCLUDED_VIEW_LIMIT, None));
    }
    Ok(source)
}

fn missing() -> Error {
    Error::new(ErrorKind::Load, "view not found", None)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex, mpsc},
        time::Duration,
    };

    use oxblade::{loader::MemoryLoader, region::Registration};
    use serde_json::json;

    use super::ON_COMPILE_CONTENTION;
    use crate::StringBlade;

    struct ClearContentionHook;

    impl Drop for ClearContentionHook {
        fn drop(&mut self) {
            *ON_COMPILE_CONTENTION
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        }
    }

    #[test]
    fn competing_compile_allows_a_nested_render_on_the_other_engine() -> Result<(), Box<dyn std::error::Error>>
    {
        let _clear = ClearContentionHook;
        let (b_registered_tx, b_registered_rx) = mpsc::channel();
        let (a_entered, a_ready) = mpsc::channel();
        let (b_contended_tx, b_contended_rx) = mpsc::channel();
        let b_contended_rx = Mutex::new(b_contended_rx);
        let events: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
        let b_events = Arc::clone(&events);
        let b_thread_id: Arc<Mutex<Option<std::thread::ThreadId>>> = Arc::new(Mutex::new(None));
        let b_thread_id_check = Arc::clone(&b_thread_id);

        let b = Arc::new(
            StringBlade::builder(MemoryLoader::new())
                .extend(|builder| {
                    builder.echo_source(Registration::new("test.concurrent_b", "1"), move |_| {
                        let is_b_thread =
                            *b_thread_id_check.lock().expect("tid lock") == Some(std::thread::current().id());
                        b_events.lock().expect("events lock").push(if is_b_thread {
                            "b_compile"
                        } else {
                            "a_nested_compile"
                        });
                        Ok(None)
                    })
                })?
                .build()?,
        );
        let nested = Arc::clone(&b);
        let a_events = Arc::clone(&events);
        let a = StringBlade::builder(MemoryLoader::new())
            .extend(|builder| {
                builder.echo_source(Registration::new("test.concurrent", "1"), move |_| {
                    a_entered.send(()).expect("the second thread is waiting");
                    b_contended_rx
                        .lock()
                        .expect("lock")
                        .recv_timeout(Duration::from_secs(5))
                        .expect("second thread observed the held compile lock");
                    let html = nested
                        .render_str("nested {{ m }}", &json!({ "m": 2 }))
                        .map_err(|error| {
                            oxblade::error::Error::new(
                                oxblade::error::ErrorKind::Render,
                                error.to_string(),
                                None,
                            )
                        })?;
                    a_events.lock().expect("events lock").push("a_nested_done");
                    Ok(Some(format!("'{html}'")))
                })
            })?
            .build()?;

        let (results, finished) = mpsc::channel();
        let a_results = results.clone();
        let second = std::thread::spawn(move || {
            let tid = std::thread::current().id();
            *b_thread_id.lock().expect("tid lock") = Some(tid);
            *ON_COMPILE_CONTENTION
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((tid, b_contended_tx));
            b_registered_tx.send(()).expect("main thread waiting");
            a_ready
                .recv_timeout(Duration::from_secs(5))
                .expect("first compile entered");
            let _ = results.send(("b", b.render_str("other {{ m }}", &json!({ "m": 3 }))));
        });
        b_registered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("second thread installed contention hook");
        let first = std::thread::spawn(move || {
            let _ = a_results.send(("a", a.render_str("{{ n }}", &json!({ "n": 1 }))));
        });

        let mut actual = BTreeMap::new();
        for _ in 0..2 {
            let (engine, html) = finished.recv_timeout(Duration::from_secs(5))?;
            actual.insert(engine, html?);
        }
        first.join().expect("first render thread completed");
        second.join().expect("second render thread completed");
        assert_eq!(actual["a"], "nested 2");
        assert_eq!(actual["b"], "other 3");
        assert_eq!(
            *events.lock().expect("events lock"),
            vec!["a_nested_compile", "a_nested_done", "b_compile"]
        );
        Ok(())
    }
}
