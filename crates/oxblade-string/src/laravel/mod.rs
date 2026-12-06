//! Register a string and database Blade renderer with Laravel for Rust.
//!
//! The renderer can include the application's `resources/views` files. Only render
//! trusted templates, whether they come from a string or a model field.
//!
//! ```no_run
//! use laravel::Application;
//! use oxblade::loader::FilesystemLoader;
//! use oxblade_string::{StringBlade, laravel::StringBladeServiceProvider};
//!
//! # async fn example() -> Result<(), oxblade_string::Error> {
//! let app = Application::configure()
//!     .with_providers(|providers| {
//!         providers.add(StringBladeServiceProvider::new());
//!     })
//!     .create();
//! let blade = app.resolve::<StringBlade<FilesystemLoader>>().await;
//! let html = blade.render_str("Hello {{ name }}", &serde_json::json!({"name": "Ada"}))?;
//! assert_eq!(html, "Hello Ada");
//! # Ok(())
//! # }
//! ```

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

use crate::{CacheOptions, DbOptions, Error, Limits, StringBlade};

/// The renderer's application config, corresponding to PHP's `config/blade.php`
/// and `config/db-blade-compiler.php`.
///
/// Set this section in the application's config to override the provider's defaults.
/// `STRING_BLADE_CACHE_TIMEOUT` is read only when supplying a default section.
///
/// ```
/// use std::time::Duration;
/// use oxblade_string::laravel::StringBladeConfig;
///
/// let config = StringBladeConfig::default().with_cache_timeout(Duration::from_secs(60))?;
/// assert_eq!(config.cache_timeout(), Duration::from_secs(60));
/// # Ok::<(), Box<oxblade_string::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct StringBladeConfig {
    cache_timeout: Duration,
    /// The renderer's resource limits. Neither PHP package sets these limits.
    pub limits: Limits,
    /// The model field and cache settings. PHP: `config('db-blade-compiler')`.
    pub db: DbOptions,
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
    /// The default reuse time for a compiled string template.
    /// PHP: `blade.secondsTemplateCacheExpires`, 300 seconds by default.
    #[must_use]
    pub const fn cache_timeout(&self) -> Duration {
        self.cache_timeout
    }

    /// The renderer's resource limits. Neither PHP package sets these limits.
    #[must_use]
    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The model field and cache settings. PHP: `config('db-blade-compiler')`.
    #[must_use]
    pub const fn db(&self) -> &DbOptions {
        &self.db
    }

    /// Sets PHP's `blade.secondsTemplateCacheExpires` for string templates.
    ///
    /// # Errors
    ///
    /// Returns a configuration error if the duration is zero. To request recompilation
    /// via the environment, set `STRING_BLADE_CACHE_TIMEOUT=0`.
    pub fn with_cache_timeout(self, cache_timeout: Duration) -> Result<Self, Box<Error>> {
        if cache_timeout.is_zero() {
            return Err(Box::new(Error::config(
                "the cache timeout must be greater than zero",
            )));
        }
        Ok(Self {
            cache_timeout,
            ..self
        })
    }

    /// Sets the renderer's resource limits. Neither PHP package has an equivalent.
    #[must_use]
    pub fn with_limits(self, limits: Limits) -> Self {
        Self { limits, ..self }
    }

    /// Sets the model field and cache settings from PHP's `config('db-blade-compiler')`.
    #[must_use]
    pub fn with_db(self, db: DbOptions) -> Self {
        Self { db, ..self }
    }
}

fn cache_timeout_from_env(env: &Env) -> Duration {
    // Reading a u64 through Env would record a validation error. Read text so an
    // invalid value can fall back without stopping the application's startup.
    env.get::<String>("STRING_BLADE_CACHE_TIMEOUT")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map_or_else(|| CacheOptions::default().default_expires(), Duration::from_secs)
}

/// Registers a shared [`StringBlade<FilesystemLoader>`] in the Laravel container.
///
/// This is the Laravel for Rust counterpart of the PHP packages' service providers.
/// See the [module example](crate::laravel) for registration and resolution.
#[derive(Default)]
pub struct StringBladeServiceProvider {
    built: OnceLock<Result<Arc<StringBlade<FilesystemLoader>>, Box<Error>>>,
}

impl StringBladeServiceProvider {
    /// Creates a provider to add to the application's provider list.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl ServiceProvider for StringBladeServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        if config.get::<StringBladeConfig>().is_none() {
            config.set(StringBladeConfig {
                cache_timeout: cache_timeout_from_env(env),
                ..StringBladeConfig::default()
            });
        }
    }

    fn register(&self, app: &mut Registrar) {
        if let Ok(blade) = self.built.get_or_init(|| build(app.config())) {
            app.instance_as(Arc::clone(blade));
        }
    }

    async fn boot(&self, app: &Container) -> ::laravel::Result<()> {
        self.built
            .get_or_init(|| build(app.config()))
            .as_ref()
            .map(|_| ())
            .map_err(|error| std::io::Error::other(error.to_string()).into())
    }
}

fn build(config: &Config) -> Result<Arc<StringBlade<FilesystemLoader>>, Box<Error>> {
    let loader = FilesystemLoader::new(config.app.resource_path("views"));
    let options = config.get::<StringBladeConfig>().cloned().unwrap_or_default();
    StringBlade::builder(loader)
        .limits(options.limits)
        .cache(CacheOptions::default().with_default_expires(options.cache_timeout))
        .db_options(options.db)
        .build()
        .map(Arc::new)
        .map_err(Box::new)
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
    fn missing_or_invalid_environment_timeout_falls_back_without_invalidating_env() {
        let default = Duration::from_secs(300);
        assert_eq!(cache_timeout_from_env(&Env::default()), default);
        for value in ["", "not a number", "-1", "1.5", "18446744073709551616"] {
            let env = Env::from_iter([("STRING_BLADE_CACHE_TIMEOUT", value)]);
            assert_eq!(cache_timeout_from_env(&env), default, "{value:?}");
            assert!(env.validate().is_ok(), "{value:?}");
        }
    }

    #[test]
    fn config_hook_preserves_an_existing_section() {
        let expected = StringBladeConfig::default()
            .with_cache_timeout(Duration::from_secs(90))
            .unwrap();
        let env = Env::from_iter([("STRING_BLADE_CACHE_TIMEOUT", "45")]);
        let mut config = Config::from_env(&env);
        config.set(expected.clone());

        StringBladeServiceProvider::new().config(&mut config, &env);

        assert_eq!(config.get::<StringBladeConfig>(), Some(&expected));
    }

    #[test]
    fn explicit_cache_timeout_rejects_zero() {
        assert!(
            StringBladeConfig::default()
                .with_cache_timeout(Duration::ZERO)
                .is_err()
        );
    }
}
