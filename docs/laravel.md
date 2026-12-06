# Laravel

Use the crate in a Laravel for Rust application: one engine as a service, configured from the
application's configuration and the environment.

## Add the provider

Enable the `laravel` feature and add the provider to the application:

```toml
oxblade-string = { version = "0.1", features = ["laravel"] }
```

```rust
use oxblade::loader::FilesystemLoader;
use oxblade_string::{StringBlade, laravel::StringBladeServiceProvider};

let app = laravel::Application::configure()
    .with_providers(|providers| {
        providers.add(StringBladeServiceProvider::new());
    })
    .create();
app.boot().await.map_err(|error| error.to_string())?;

let blade = app.resolve::<StringBlade<FilesystemLoader>>().await;
let html = blade.render_str("Hello {{ name }}", &serde_json::json!({ "name": "Ada" }))?;
```

The provider registers one `Arc<StringBlade<FilesystemLoader>>`. Resolving it twice gives the
same engine. Its templates include views under `resources/views`, as `.blade.html` files.

## Configuration

`StringBladeConfig` takes the place of PHP's `config/blade.php` and
`config/db-blade-compiler.php`. Set it in the application's configuration hook:

```rust
use std::time::Duration;
use oxblade_string::{DbOptions, Limits, laravel::StringBladeConfig};

let app = laravel::Application::configure()
    .with_providers(|providers| {
        providers.add(StringBladeServiceProvider::new());
    })
    .with_config(|config, _| {
        config.set(
            StringBladeConfig::default()
                .with_cache_timeout(Duration::from_secs(600))
                .with_limits(Limits::default().with_data_bytes(512 * 1024).unwrap())
                .with_db(DbOptions::default().with_default_field("body").unwrap()),
        );
    })
    .create();
```

| Setting | PHP | Default |
| --- | --- | --- |
| `cache_timeout` | `blade.secondsTemplateCacheExpires` | 300 seconds |
| `limits` | none | see [Security](security.md) |
| `db` | `config('db-blade-compiler')` | `content`, cache off |

## Environment

When the application does not set `StringBladeConfig`, the provider reads
`STRING_BLADE_CACHE_TIMEOUT`: a non-negative whole number of seconds, as PHP's
`config/blade.php` does. A missing, empty or unreadable value gives the 300 second default.

```text
STRING_BLADE_CACHE_TIMEOUT=600
```

An application's configuration wins over the environment.

## What the provider does not do

PHP's packages replace the application's view factory, so a string template shares the
application's compiler, finder and shared data. In Laravel for Rust 0.2 an engine receives a
template only after the framework resolved a view file, so a package cannot hand the
application's Blade engine an in-memory source. The engine registered here keeps its own
registrations: register helpers, directives, conditions and components on it, as PHP's string
compiler is a separate instance too.

When the framework can render an in-memory view source through the application's engine, a
later release will offer that path.
