//! The engine: a Blade template held in a string, rendered by the oxblade engine.

use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, Ordering as AtomicOrdering},
};

use oxblade::{
    Helper,
    compile::Program,
    engine::{Environment, EnvironmentBuilder, Options, RequestContext},
    extend::{
        ComponentContext, Condition, DirectiveArgs, DirectiveContext, DirectiveOutput, Output,
        PrefixComponentRender,
    },
    loader::{Loader, Source},
    span::SourceMap,
    value::ValueMap,
};
use serde_json::Value as Json;

use crate::{
    cache::{Cache, CacheOptions, Clock, Digest, SystemClock, db_expired, string_expired},
    data::{self, Markup},
    db::{DbOptions, DbTemplate, db_cache_key},
    error::{Error, ErrorKind, LimitKind, TemplateLabel},
    limits::Limits,
    loader::{Current, ROOT, RootLoader},
    template::StringTemplate,
};

/// Renders Blade templates that live in memory.
///
/// Rust port of `wpb/string-blade-compiler` and `flynsarmy/db-blade-compiler`. A template is
/// rendered with what is registered on the engine (helpers, directives, components) and the
/// views its loader finds for `@include` and `@extends`.
///
/// **A template is code.** As in PHP, it can call every helper registered on the engine and
/// print any data it is given without escaping. Render only templates you trust; content
/// written by untrusted authors is not supported.
///
/// ```
/// use oxblade::loader::MemoryLoader;
/// use oxblade_string::StringBlade;
///
/// let blade = StringBlade::builder(MemoryLoader::new()).build().unwrap();
/// let html = blade
///     .render_str("Hello {{ name }}", &serde_json::json!({ "name": "<Ada>" }))
///     .unwrap();
/// assert_eq!(html, "Hello &lt;Ada&gt;");
/// ```
pub struct StringBlade<L> {
    env: Environment<RootLoader<L>>,
    cache: Cache,
    limits: Limits,
    clock: Arc<dyn Clock>,
    force: AtomicBool,
    db: DbOptions,
    compile_lock: Mutex<()>,
}

/// The engine's type over the loader that has no views.
pub type StandaloneBlade = StringBlade<oxblade::loader::MemoryLoader>;

impl<L: Loader> StringBlade<L> {
    /// Starts building an engine whose templates resolve includes through `loader`.
    ///
    /// `MemoryLoader::new()` gives templates no views to include.
    pub fn builder(loader: L) -> StringBladeBuilder<L> {
        StringBladeBuilder {
            builder: Environment::builder(RootLoader { inner: loader }),
            limits: Limits::default(),
            cache: CacheOptions::default(),
            clock: Arc::new(SystemClock),
            db: DbOptions::default(),
        }
    }

    /// The limits of this engine.
    #[must_use]
    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The cache settings of this engine.
    #[must_use]
    pub fn cache_options(&self) -> &CacheOptions {
        self.cache.options()
    }

    /// The database settings of this engine. PHP: `config('db-blade-compiler')`.
    #[must_use]
    pub fn db_options(&self) -> &DbOptions {
        &self.db
    }

    /// Makes every render compile its template again, or lets compiled templates be reused.
    ///
    /// PHP: `setForceTemplateRecompile`, a development switch that ignores the reuse time.
    pub fn set_force_recompile(&self, on: bool) {
        self.force.store(on, AtomicOrdering::SeqCst);
    }

    /// Whether every render compiles its template again.
    #[must_use]
    pub fn force_recompile(&self) -> bool {
        self.force.load(AtomicOrdering::SeqCst)
    }

    /// Renders a template with a JSON object as its data.
    ///
    /// PHP: `view(['template' => …], $data)->render()`. `{{ }}` escapes the data.
    pub fn render(&self, template: &StringTemplate, data: &Json) -> Result<String, Error> {
        let map = data::prepare(data, &[], &self.limits)?;
        self.render_data(template, map, &RequestContext::default())
    }

    /// Renders a template with data in which the application declares fields trusted markup.
    ///
    /// PHP: a field that holds an `HtmlString`. `{{ }}` prints such a value as it is, and so
    /// it does here; any other value is escaped.
    pub fn render_with_markup(
        &self,
        template: &StringTemplate,
        data: &Json,
        markup: Markup<'_>,
    ) -> Result<String, Error> {
        let map = data::prepare(data, markup, &self.limits)?;
        self.render_data(template, map, &RequestContext::default())
    }

    /// Renders a template with the request's facts: session, errors, user, environment.
    ///
    /// PHP helpers that read the request (`@csrf`, `@error`, `@env`, `auth()`) find it
    /// themselves. Here the caller passes what the template may see.
    pub fn render_with_request<'a>(
        &self,
        template: &StringTemplate,
        data: &'a Json,
        request: &RequestContext<'a>,
    ) -> Result<String, Error> {
        let map = data::prepare(data, &[], &self.limits)?;
        self.render_data(template, map, request)
    }

    /// Renders a template source with a JSON object as its data and the default options.
    pub fn render_str(&self, source: &str, data: &Json) -> Result<String, Error> {
        self.render(&StringTemplate::new(source), data)
    }

    /// Renders the default field of a model. PHP: `DbView::make($model, $data)->render()`.
    ///
    /// Only `data` is in scope, as in PHP: the model's other fields are not variables.
    pub fn render_db(&self, model: &dyn DbTemplate, data: &Json) -> Result<String, Error> {
        self.render_db_field(model, self.db.default_field(), data)
    }

    /// Renders one field of a model.
    ///
    /// PHP: the fourth argument of `DbView::make()`, or `DbView::field()`.
    pub fn render_db_field(&self, model: &dyn DbTemplate, field: &str, data: &Json) -> Result<String, Error> {
        let map = data::prepare(data, &[], &self.limits)?;
        let Some(source) = model.field(field) else {
            return Err(Error::new(ErrorKind::MissingField {
                field: field.to_owned(),
            }));
        };
        let key = db_cache_key(&model.table(), field, &model.id());
        let label = TemplateLabel::new(&key, None);
        let cache = self.db.cache();
        let updated_at = model.updated_at();
        // PHP rewrites its compiled file on every database render, so a reused entry counts
        // as compiled again now.
        self.render_source(
            Plan {
                source: Arc::from(source.as_ref()),
                label,
                key: format!("db:{key}"),
                expired: Box::new(move |entries, key, digest, _| {
                    db_expired(cache, entries.find(key, digest), updated_at)
                }),
                touch_after_render: true,
            },
            map,
            &RequestContext::default(),
        )
    }

    fn render_data<'a>(
        &self,
        template: &StringTemplate,
        data: ValueMap<'a>,
        request: &RequestContext<'a>,
    ) -> Result<String, Error> {
        let key = template.effective_cache_key();
        let label = TemplateLabel::new(&key, template.ref_key());
        let ttl = template
            .expires_after()
            .unwrap_or(self.cache.options().default_expires());
        let forced = self.force_recompile();
        self.render_source(
            Plan {
                source: Arc::from(template.source()),
                label,
                key: format!("string:{key}"),
                expired: Box::new(move |cache, key, digest, now| {
                    string_expired(cache.find(key, digest), Some(ttl), forced, now)
                }),
                touch_after_render: false,
            },
            data,
            request,
        )
    }

    /// Reuses the compiled program when the plan allows it, else compiles the source once,
    /// then renders. The compiled program is handed to the engine by the loader.
    fn render_source<'a>(
        &self,
        plan: Plan,
        data: ValueMap<'a>,
        request: &RequestContext<'a>,
    ) -> Result<String, Error> {
        let Plan {
            source,
            label,
            key,
            expired,
            touch_after_render,
        } = plan;
        if source.len() > self.limits.template_bytes() {
            return Err(self.limits.exceeded(LimitKind::TemplateBytes).with_label(label));
        }
        let digest = Digest::of(&source);
        let now = self.clock.now();
        let program = if expired(&self.cache, &key, digest, now) {
            Some(self.compile(&source, &key, digest, now, &label)?)
        } else {
            self.cache.program(&key)
        };
        let _current = Current::push(Arc::clone(&source), program);
        let html = self
            .env
            .render_layers(ROOT, [data], request, None)
            .map_err(|error| Error::from(error).with_label(label))?;
        if touch_after_render {
            self.cache.touch(&key, now);
        }
        Ok(html)
    }

    fn compile(
        &self,
        source: &Arc<str>,
        key: &str,
        digest: Digest,
        now: u64,
        label: &TemplateLabel,
    ) -> Result<Arc<Program>, Error> {
        // One compile at a time per engine, so concurrent renders cannot multiply the work.
        let _lock = self.compile_lock.lock().unwrap_or_else(PoisonError::into_inner);
        let _current = Current::push(Arc::clone(source), None);
        let compiled = self
            .env
            .compile_source(&Source::new(ROOT, Arc::clone(source)), &mut SourceMap::new())
            .map_err(|error| Error::from(error).with_label(label.clone()))?;
        self.cache
            .insert(key, digest, source.len(), Arc::clone(&compiled), now);
        Ok(compiled)
    }
}

/// One render: the source, the key it is stored under, and when that key may be reused.
struct Plan {
    source: Arc<str>,
    label: TemplateLabel,
    key: String,
    expired: Expired,
    /// PHP rewrites its compiled file on every database render: a reused entry is as good
    /// as compiled again now.
    touch_after_render: bool,
}

/// Whether the key's entry may be reused for a source with this digest at this time.
type Expired = Box<dyn Fn(&Cache, &str, Digest, u64) -> bool>;
/// Builds a [`StringBlade`]. Start with [`StringBlade::builder`].
///
/// Every method takes the builder by value and returns it, so settings chain. A setting that
/// is refused returns the error in its place.
pub struct StringBladeBuilder<L> {
    builder: EnvironmentBuilder<RootLoader<L>>,
    limits: Limits,
    cache: CacheOptions,
    clock: Arc<dyn Clock>,
    db: DbOptions,
}

impl<L: Loader> StringBladeBuilder<L> {
    /// Sets the limits. Defaults: a 256 KiB template, 1 MiB of data, 1 MiB of output.
    #[must_use]
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets the size of the compiled-template cache and its default reuse time.
    ///
    /// PHP: `config('blade.secondsTemplateCacheExpires')`, 300 seconds by default.
    #[must_use]
    pub fn cache(mut self, cache: CacheOptions) -> Self {
        self.cache = cache;
        self
    }

    /// Sets the clock the reuse rules read. The system clock is the default.
    #[must_use]
    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Sets the database settings: the default field and the cache switch.
    #[must_use]
    pub fn db_options(mut self, options: DbOptions) -> Self {
        self.db = options;
        self
    }

    /// Registers a function templates can call.
    ///
    /// PHP: a global function, or a helper the application registers. Restricted to what the
    /// application registers here.
    pub fn helper(mut self, name: &str, helper: Helper) -> Result<Self, Error> {
        check_name(name)?;
        self.builder = self.builder.helper(name, helper);
        Ok(self)
    }

    /// Registers a directive oxblade expands into the given template before compiling.
    ///
    /// PHP: `StringBlade::directive($name, $handler)` returning PHP code.
    pub fn directive(mut self, name: &str, template: impl Into<String>) -> Result<Self, Error> {
        check_name(name)?;
        self.builder = self
            .builder
            .directive(name, template)
            .map_err(|error| Error::config(format!("directive `{name}`: {error}")))?;
        Ok(self)
    }

    /// Registers a directive whose callback writes its own output.
    pub fn directive_fn<F>(mut self, name: &str, callback: F) -> Result<Self, Error>
    where
        F: for<'r, 'a> Fn(
                DirectiveArgs<'r, 'a>,
                &mut DirectiveOutput<'_>,
                &DirectiveContext<'r, 'a>,
            ) -> oxblade::error::Result<()>
            + Send
            + Sync
            + 'static,
    {
        check_name(name)?;
        self.builder = self
            .builder
            .directive_fn(name, callback)
            .map_err(|error| Error::config(format!("directive `{name}`: {error}")))?;
        Ok(self)
    }

    /// Registers a custom condition: `@name(…)` … `@else…` … `@endname`.
    ///
    /// PHP: `StringBlade::if($name, $handler)`.
    pub fn condition<Args>(mut self, name: &str, callback: impl Condition<Args>) -> Result<Self, Error> {
        check_name(name)?;
        self.builder = self
            .builder
            .condition(name, callback)
            .map_err(|error| Error::config(format!("condition `{name}`: {error}")))?;
        Ok(self)
    }

    /// Handles the component tags that start with `prefix` with one callback.
    pub fn component_prefix(
        mut self,
        prefix: impl Into<String>,
        render: impl Fn(
            &str,
            &str,
            &ComponentContext<'_, '_>,
            &mut Output,
        ) -> oxblade::error::Result<PrefixComponentRender>
        + Send
        + Sync
        + 'static,
    ) -> Result<Self, Error> {
        let prefix = prefix.into();
        check_name(&prefix)?;
        self.builder = self.builder.component_prefix(prefix, render);
        Ok(self)
    }

    /// Applies any other registration oxblade's builder offers: components, creators,
    /// composers, include aliases, source hooks.
    pub fn extend(
        mut self,
        configure: impl FnOnce(EnvironmentBuilder<RootLoader<L>>) -> EnvironmentBuilder<RootLoader<L>>,
    ) -> Result<Self, Error> {
        self.builder = configure(self.builder);
        Ok(self)
    }

    /// Builds the engine.
    pub fn build(self) -> Result<StringBlade<L>, Error> {
        let options = Options {
            double_encode: true,
            limits: self.limits.engine(),
        };
        Ok(StringBlade {
            env: self
                .builder
                .options(options)
                .work_limit(self.limits.work())
                .build(),
            cache: Cache::new(self.cache),
            limits: self.limits,
            clock: self.clock,
            force: AtomicBool::new(false),
            db: self.db,
            compile_lock: Mutex::new(()),
        })
    }
}

fn check_name(name: &str) -> Result<(), Error> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'-'));
    if valid {
        Ok(())
    } else {
        Err(Error::config(
            "a name is 1 to 64 bytes of letters, digits, `_`, `:` and `-`",
        ))
    }
}
