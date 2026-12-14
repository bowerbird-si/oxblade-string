//! The engine: a Blade template held in a string, rendered by the oxblade engine.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use oxblade::{
    Helper,
    engine::{Environment, EnvironmentBuilder, Options, RequestContext},
    extend::{
        ComponentContext, Condition, DirectiveArgs, DirectiveContext, DirectiveOutput, Output,
        PrefixComponentRender,
    },
    loader::Loader,
    value::ValueMap,
};
use serde_json::Value as Json;

use crate::{
    cache::{Cache, CacheOptions, Clock, Found, SystemClock, db_expired, string_expired},
    data::{self, Markup},
    db::{DbOptions, DbTemplate, db_cache_key},
    error::{Error, LimitKind, TemplateLabel},
    limits::Limits,
    loader::{Current, ROOT, RootLoader},
    request,
    template::StringTemplate,
};

/// What the engine and its loader share: the compiled-template cache and the count of
/// compiles.
pub(crate) struct Shared {
    pub(crate) cache: Cache,
    /// How many templates were compiled.
    pub(crate) compiles: AtomicU64,
}

impl Shared {
    fn new(cache: CacheOptions, clock: Arc<dyn Clock>) -> Self {
        Self {
            cache: Cache::new(cache, clock),
            compiles: AtomicU64::new(0),
        }
    }

    fn now(&self) -> u64 {
        self.cache.now()
    }
}

/// One render: the template, the key its compiled form is stored under, and when that
/// entry may be reused.
pub(crate) struct Plan {
    pub(crate) source: Arc<str>,
    pub(crate) key: String,
    /// When the render started.
    pub(crate) now: u64,
    pub(crate) expired: Expired,
    /// PHP rewrites its compiled file on every database render: a reused entry is as good
    /// as compiled again now.
    pub(crate) touch_after_render: bool,
}

/// Whether the key's entry may be reused for a source with this digest at this time.
type Expired = Box<dyn Fn(Found, u64) -> bool>;

/// The label of a template that is too large to be keyed.
const OVERSIZED: &str = "<too large>";

/// Renders Blade templates that live in memory.
///
/// Rust port of `wpb/string-blade-compiler` and `flynsarmy/db-blade-compiler`. A template is
/// rendered with what is registered on the engine (helpers, directives, components) and the
/// views its loader finds for `@include` and `@extends`.
///
/// **A template is code.** As in PHP, it can call every helper registered on the engine and
/// print any data it is given without escaping. Render only templates you trust. For
/// templates from authors you do not trust, use [`crate::RestrictedBlade`].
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
    shared: Arc<Shared>,
    limits: Limits,
    force: AtomicBool,
    db: DbOptions,
}

/// The engine's type over the loader that has no views.
pub type StandaloneBlade = StringBlade<oxblade::loader::MemoryLoader>;

impl<L: Loader> StringBlade<L> {
    /// Starts building an engine whose templates resolve includes through `loader`.
    ///
    /// `MemoryLoader::new()` gives templates no views to include.
    pub fn builder(loader: L) -> StringBladeBuilder<L> {
        let shared = Arc::new(Shared::new(CacheOptions::default(), Arc::new(SystemClock)));
        StringBladeBuilder {
            builder: Environment::builder(RootLoader {
                inner: loader,
                shared: Arc::clone(&shared),
            }),
            shared,
            limits: Limits::default(),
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
    pub fn cache_options(&self) -> CacheOptions {
        self.shared.cache.options()
    }

    /// The database settings of this engine. PHP: `config('db-blade-compiler')`.
    #[must_use]
    pub fn db_options(&self) -> &DbOptions {
        &self.db
    }

    /// How many templates this engine has compiled.
    ///
    /// A render that reuses a compiled template does not count. Neither does a render that
    /// oxblade serves from the program it keeps for the last template it rendered under
    /// `<string>`, when the next render's template is byte-identical: that render compiles
    /// nothing at all.
    #[must_use]
    pub fn compiles(&self) -> u64 {
        self.shared.compiles.load(Ordering::Relaxed)
    }

    /// Makes renders compile their string templates again instead of reusing this engine's
    /// entries for their keys, or lets compiled templates be reused.
    ///
    /// PHP: `setForceTemplateRecompile`, a development switch that ignores the reuse time.
    /// It applies to string templates. A template that was not compiled since the switch
    /// was turned on is compiled on its next render; after that, each render compiles it
    /// again, unless oxblade serves it unchanged from its own program for `<string>`
    /// (see [`Self::compiles`]).
    pub fn set_force_recompile(&self, on: bool) {
        self.force.store(on, Ordering::SeqCst);
    }

    /// Whether renders compile their string templates again.
    #[must_use]
    pub fn force_recompile(&self) -> bool {
        self.force.load(Ordering::SeqCst)
    }

    /// Renders a template with a JSON object as its data.
    ///
    /// PHP: `view(['template' => …], $data)->render()`. `{{ }}` escapes the data.
    pub fn render(&self, template: &StringTemplate, data: &Json) -> Result<String, Error> {
        self.render_template(template, data, &[], None)
    }

    /// Renders a template with data in which the application declares fields trusted markup.
    ///
    /// PHP: a field that holds an `HtmlString`. `{{ }}`, `{{{ }}}` and `{!! !!}` print such
    /// a value as it is, and so they do here; any other value is escaped, and a raw echo of
    /// it is an error, except for null, which prints nothing.
    pub fn render_with_markup(
        &self,
        template: &StringTemplate,
        data: &Json,
        markup: Markup<'_>,
    ) -> Result<String, Error> {
        self.render_template(template, data, markup, None)
    }

    /// Renders a template with the request's facts: session, errors, user, environment.
    ///
    /// PHP helpers that read the request (`@csrf`, `@error`, `@env`, `@auth`) find it
    /// themselves. Here the caller passes what the template may see. Request facts have
    /// their own [`Limits::request_bytes`] cap, separate from view data. Use strings, scalars,
    /// lists, maps or borrowed JSON for request values. Engine objects have no bounded
    /// payload representation and are refused.
    pub fn render_with_request<'a>(
        &self,
        template: &StringTemplate,
        data: &'a Json,
        request: &RequestContext<'a>,
    ) -> Result<String, Error> {
        self.render_template(template, data, &[], Some(request))
    }

    /// Renders a template source with a JSON object as its data and the default options.
    pub fn render_str(&self, source: &str, data: &Json) -> Result<String, Error> {
        // Checked on the borrowed source, before anything copies or hashes it.
        if source.len() > self.limits.template_bytes() {
            return Err(self
                .limits
                .exceeded(LimitKind::TemplateBytes)
                .with_label(TemplateLabel::new(OVERSIZED, None)));
        }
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
        let key = db_cache_key(&model.table(), field, &model.id());
        let label = TemplateLabel::new(&format!("db:{key}"), None);
        let Some(source) = model.field(field) else {
            return Err(Error::missing_field(field).with_label(label));
        };
        // Checked on the borrowed field, before anything copies it.
        if source.len() > self.limits.template_bytes() {
            return Err(self.limits.exceeded(LimitKind::TemplateBytes).with_label(label));
        }
        let map = self
            .prepare(data, &[])
            .map_err(|error| error.with_label(label.clone()))?;
        let cache = self.db.cache();
        let updated_at = model.updated_at();
        // PHP rewrites its compiled file on every database render, so a reused entry counts
        // as compiled again now.
        let plan = Plan {
            key: format!("db:{key}"),
            now: self.shared.now(),
            expired: Box::new(move |found, _| db_expired(cache, found, updated_at)),
            touch_after_render: true,
            source: Arc::from(source.as_ref()),
        };
        self.render_plan(plan, label, map, &RequestContext::default())
    }

    fn render_template<'a>(
        &self,
        template: &StringTemplate,
        data: &'a Json,
        markup: Markup<'a>,
        request: Option<&RequestContext<'a>>,
    ) -> Result<String, Error> {
        let (plan, label) = self.string_plan(template)?;
        let prepared_request = match request {
            Some(request) => Some(
                request::prepare(request, self.limits.request_bytes())
                    .map_err(|error| error.with_label(label.clone()))?,
            ),
            None => None,
        };
        let map = self
            .prepare(data, markup)
            .map_err(|error| error.with_label(label.clone()))?;
        match prepared_request.as_ref() {
            Some(request) => self.render_plan(plan, label, map, request),
            None => self.render_plan(plan, label, map, &RequestContext::default()),
        }
    }

    /// The plan of a string template, after the checks that read nothing but its length.
    fn string_plan(&self, template: &StringTemplate) -> Result<(Plan, TemplateLabel), Error> {
        let source = template.source_arc();
        if source.len() > self.limits.template_bytes() {
            // No key is derived from a template over the limit: that would read all of it
            // to label an error.
            let label = TemplateLabel::new(template.cache_key().unwrap_or(OVERSIZED), template.ref_key());
            return Err(self.limits.exceeded(LimitKind::TemplateBytes).with_label(label));
        }
        // Checked on the borrowed key, before anything copies it.
        if template
            .cache_key()
            .is_some_and(|key| key.len() > crate::cache::MAX_KEY_BYTES)
        {
            return Err(Error::config("a cache key is at most 1024 bytes"));
        }
        let key = template.effective_cache_key();
        let label = TemplateLabel::new(&key, template.ref_key());
        let ttl = template
            .expires_after()
            .unwrap_or(self.shared.cache.options().default_expires());
        let forced = self.force_recompile();
        let plan = Plan {
            key: format!("string:{key}"),
            now: self.shared.now(),
            expired: Box::new(move |found, now| string_expired(found, Some(ttl), forced, now)),
            touch_after_render: false,
            source,
        };
        Ok((plan, label))
    }

    fn prepare<'a>(&self, data: &'a Json, markup: Markup<'a>) -> Result<ValueMap<'a>, Error> {
        data::prepare(data, markup, &self.limits)
    }

    /// Renders the plan's template. The loader hands the engine the compiled program, and
    /// compiles it there when the plan's rule does not admit the key's entry.
    fn render_plan<'a>(
        &self,
        plan: Plan,
        label: TemplateLabel,
        data: ValueMap<'a>,
        request: &RequestContext<'a>,
    ) -> Result<String, Error> {
        let touch = plan.touch_after_render;
        let now = plan.now;
        let current = Current::push(plan, self.limits.included_view_bytes());
        let rendered = self.env.render_layers(ROOT, [data], request, None);
        let generation = current.generation();
        drop(current);
        let html = rendered.map_err(|error| Error::from(error).with_label(label))?;
        if touch && let Some(generation) = generation {
            self.shared.cache.touch(generation, now);
        }
        Ok(html)
    }
}

/// Builds a [`StringBlade`]. Start with [`StringBlade::builder`].
///
/// Every method takes the builder by value and returns it, so settings chain. A setting that
/// is refused returns the error in its place.
pub struct StringBladeBuilder<L> {
    builder: EnvironmentBuilder<RootLoader<L>>,
    shared: Arc<Shared>,
    limits: Limits,
    db: DbOptions,
}

impl<L: Loader> StringBladeBuilder<L> {
    /// Sets the limits. Defaults: a 256 KiB template, 256 KiB of data, 1 MiB of output.
    #[must_use]
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets the size of the compiled-template cache and the default reuse time of string
    /// templates.
    ///
    /// PHP: `config('blade.secondsTemplateCacheExpires')`, 300 seconds by default.
    #[must_use]
    pub fn cache(self, cache: CacheOptions) -> Self {
        self.shared.cache.set_options(cache);
        self
    }

    /// Sets the clock the reuse rules read. The system clock is the default.
    #[must_use]
    pub fn clock(self, clock: Arc<dyn Clock>) -> Self {
        self.shared.cache.set_clock(clock);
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
    /// PHP: a global function, or a helper the application registers. The engine's own
    /// built-ins stay available to templates beside these. The name is one identifier:
    /// letters, digits and `_`, starting with a letter or `_`. A call of any other spelling
    /// would not parse as a call, so such a name is refused.
    pub fn helper(mut self, name: &str, helper: Helper) -> Result<Self, Error> {
        check_helper_name(name)?;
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
    ///
    /// Three settings stay the engine's whatever the closure does: the limits, the work
    /// limit, and HTML mode, which `{{ }}` escaping depends on. Anything else the closure
    /// turns on, such as oxblade's debug directives, changes what templates can do: it is
    /// the application's decision, reviewed like the templates.
    pub fn extend(
        mut self,
        configure: impl FnOnce(EnvironmentBuilder<RootLoader<L>>) -> EnvironmentBuilder<RootLoader<L>>,
    ) -> Result<Self, Error> {
        self.builder = configure(self.builder);
        Ok(self)
    }

    /// Builds the engine.
    pub fn build(self) -> Result<StringBlade<L>, Error> {
        // The settings a closure in `extend` must not change: the budgets, the work limit,
        // and HTML mode, which `{{ }}` escaping depends on.
        let env = self
            .builder
            .options(
                Options::default()
                    .with_double_encode(true)
                    .with_limits(self.limits.engine()),
            )
            .work_limit(self.limits.work())
            .plain_text(false)
            .build();
        Ok(StringBlade {
            env,
            shared: self.shared,
            limits: self.limits,
            force: AtomicBool::new(false),
            db: self.db,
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

/// A helper's name has to read as one name in an expression. A call spelled `two-words()`
/// parses as a subtraction, so a helper cannot carry that name.
fn check_helper_name(name: &str) -> Result<(), Error> {
    let mut bytes = name.bytes();
    let valid = !name.is_empty()
        && name.len() <= 64
        && bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    if valid {
        Ok(())
    } else {
        Err(Error::config(
            "a helper is named by 1 to 64 bytes of letters, digits and `_`, and starts with a letter or `_`",
        ))
    }
}
