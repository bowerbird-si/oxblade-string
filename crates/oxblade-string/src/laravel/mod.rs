//! Register a string and database Blade renderer with Laravel for Rust.
//!
//! The renderer's templates can include the application's `resources/views` files.
//! Render only templates you trust, whether they come from a string or a model field.
//!
//! ```no_run
//! use oxblade::loader::FilesystemLoader;
//! use oxblade_string::{StringBlade, laravel::StringBladeServiceProvider};
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let app = laravel::Application::configure()
//!     .with_providers(|providers| {
//!         providers.add(StringBladeServiceProvider::new());
//!     })
//!     .create();
//! app.boot().await.map_err(|error| error.to_string())?;
//! let blade = app.resolve::<StringBlade<FilesystemLoader>>().await;
//! let html = blade.render_str("Hello {{ name }}", &serde_json::json!({ "name": "Ada" }))?;
//! assert_eq!(html, "Hello Ada");
//! # Ok(())
//! # }
//! ```
//!
//! Community package, not affiliated with Laravel.

use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

use ::laravel::{
    config::{Config, Env},
    container::{Container, Registrar},
    foundation::ServiceProvider,
};
use oxblade::loader::FilesystemLoader;

use crate::{CacheOptions, DbOptions, Limits, RestrictedBlade, StringBlade};

/// The engine's settings in the application's configuration.
///
/// They take the place of PHP's `config/blade.php` and `config/db-blade-compiler.php`.
/// Set the section in the application's own configuration hook to change it; the provider
/// only supplies it when the application has not.
///
/// ```
/// use std::time::Duration;
/// use oxblade_string::laravel::StringBladeConfig;
///
/// let config = StringBladeConfig::default().with_cache_timeout(Duration::from_secs(60));
/// assert_eq!(config.cache_timeout(), Duration::from_secs(60));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct StringBladeConfig {
    cache_timeout: Duration,
    limits: Limits,
    db: DbOptions,
}

impl Default for StringBladeConfig {
    fn default() -> Self {
        Self {
            cache_timeout: CacheOptions::default().default_expires(),
            limits: Limits::default(),
            db: DbOptions::default(),
        }
    }
}

impl StringBladeConfig {
    /// The default reuse time of a compiled string template.
    ///
    /// PHP: `blade.secondsTemplateCacheExpires`, 300 seconds by default, from
    /// `STRING_BLADE_CACHE_TIMEOUT`.
    #[must_use]
    pub const fn cache_timeout(&self) -> Duration {
        self.cache_timeout
    }

    /// The resource limits of the engine. PHP has none.
    #[must_use]
    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The model field and cache settings. PHP: `config('db-blade-compiler')`.
    #[must_use]
    pub const fn db(&self) -> &DbOptions {
        &self.db
    }

    /// Sets the default reuse time. Zero compiles every string template the loader is asked for.
    /// See [the unchanged-program shortcut](https://oss.bowerbird.si/oxblade-string/caching/#oxblades-own-program).
    #[must_use]
    pub fn with_cache_timeout(self, cache_timeout: Duration) -> Self {
        Self {
            cache_timeout,
            ..self
        }
    }

    /// Sets the resource limits.
    #[must_use]
    pub fn with_limits(self, limits: Limits) -> Self {
        Self { limits, ..self }
    }

    /// Sets the model field and cache settings.
    #[must_use]
    pub fn with_db(self, db: DbOptions) -> Self {
        Self { db, ..self }
    }
}

/// The reuse time `STRING_BLADE_CACHE_TIMEOUT` asks for.
///
/// A non-negative whole number of seconds. A missing, empty or unreadable value gives
/// PHP's default, 300 seconds.
#[must_use]
pub fn cache_timeout_from_env(env: &Env) -> Duration {
    // Reading a number through Env would record a validation error for an unreadable
    // value. Reading text lets it fall back the way PHP's config does.
    env.get::<String>("STRING_BLADE_CACHE_TIMEOUT")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map_or_else(|| CacheOptions::default().default_expires(), Duration::from_secs)
}

/// Registers a shared [StringBlade] with a [FilesystemLoader] in the application's container,
/// and optionally a shared [RestrictedBlade] via [`with_restricted`](Self::with_restricted).
///
/// It is the counterpart of the two PHP packages' service providers. The engine's templates
/// include views under `resources/views`. See the [module documentation](self) for how an
/// application adds it.
#[derive(Default)]
pub struct StringBladeServiceProvider {
    built: OnceLock<Result<Arc<StringBlade<FilesystemLoader>>, crate::Error>>,
    register_restricted: bool,
}

impl StringBladeServiceProvider {
    /// Creates the provider to add to the application's providers.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Also registers a shared [`RestrictedBlade`] in the application's container.
    ///
    /// Opt-in so the default provider leaves any earlier [`RestrictedBlade`] binding untouched.
    #[must_use]
    pub const fn with_restricted(mut self) -> Self {
        self.register_restricted = true;
        self
    }
}

impl ServiceProvider for StringBladeServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        if config.get::<StringBladeConfig>().is_none() {
            config.set(StringBladeConfig::default().with_cache_timeout(cache_timeout_from_env(env)));
        }
    }

    fn register(&self, app: &mut Registrar) {
        let settings = app
            .config()
            .get::<StringBladeConfig>()
            .cloned()
            .unwrap_or_default();
        let built = build(app.config(), settings).map(Arc::new);
        if let Ok(blade) = &built {
            app.instance_as(Arc::clone(blade));
            if self.register_restricted {
                app.instance_as(Arc::new(RestrictedBlade::new()));
            }
        }
        let _ = self.built.set(built);
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let _ = app;
        self.built
            .get_or_init(|| {
                build(
                    app.config(),
                    app.config()
                        .get::<StringBladeConfig>()
                        .cloned()
                        .unwrap_or_default(),
                )
                .map(Arc::new)
            })
            .as_ref()
            .map(|_| ())
            .map_err(|error| std::io::Error::other(error.to_string()).into())
    }
}

fn build(
    config: &Config,
    settings: StringBladeConfig,
) -> Result<StringBlade<FilesystemLoader>, crate::Error> {
    StringBlade::builder(FilesystemLoader::new(config.app.resource_path("views")))
        .limits(*settings.limits())
        .cache(CacheOptions::default().with_default_expires(settings.cache_timeout()))
        .db_options(settings.db().clone())
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_timeout_accepts_whole_nonnegative_seconds() {
        for (value, seconds) in [("45", 45), ("0", 0), (" 60 ", 60)] {
            let env = Env::from_iter([("STRING_BLADE_CACHE_TIMEOUT", value)]);
            assert_eq!(
                cache_timeout_from_env(&env),
                Duration::from_secs(seconds),
                "{value:?}"
            );
        }
    }

    #[test]
    fn missing_or_unreadable_environment_timeout_is_the_default() {
        let default = Duration::from_secs(300);
        assert_eq!(cache_timeout_from_env(&Env::default()), default);
        // PHP's config falls back the same way for a value it cannot use.
        for value in ["", "not a number", "-1", "1.5", "18446744073709551616"] {
            let env = Env::from_iter([("STRING_BLADE_CACHE_TIMEOUT", value)]);
            assert_eq!(cache_timeout_from_env(&env), default, "{value:?}");
            assert!(env.validate().is_ok(), "{value:?}");
        }
    }

    #[test]
    fn config_hook_preserves_the_application_section() {
        let expected = StringBladeConfig::default().with_cache_timeout(Duration::from_secs(90));
        let env = Env::from_iter([("STRING_BLADE_CACHE_TIMEOUT", "45")]);
        let mut config = Config::from_env(&env);
        config.set(expected.clone());

        StringBladeServiceProvider::new().config(&mut config, &env);

        assert_eq!(config.get::<StringBladeConfig>(), Some(&expected));
    }

    #[test]
    fn zero_is_a_setting_that_recompiles_every_time() {
        let config = StringBladeConfig::default().with_cache_timeout(Duration::ZERO);
        assert_eq!(config.cache_timeout(), Duration::ZERO);
        assert_eq!(config.limits(), &Limits::default());
    }
}
