# Laravel

Register `StringBladeServiceProvider` in Laravel for Rust and configure cache timeouts, limits and database options.

## Add the provider

Enable the `laravel` feature and add the provider to the application:

```toml
oxblade-string = { version = "0.5", features = ["laravel"] }
```

```rust
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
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
# assert_eq!(html, "Hello Ada");
# Ok(())
# }
```

The provider registers one `StringBlade<FilesystemLoader>` in the container. Resolving it
again gives the same engine. Call `StringBladeServiceProvider::new().with_restricted()` to also register a shared `RestrictedBlade` for untrusted templates; the default provider leaves any application-registered `RestrictedBlade` untouched. String templates include views under `resources/views`, as
`.blade.html` files. [Caching](caching.md), [database templates](database-views.md) and
[Security](security.md) describe what that engine does.

## Configuration

`StringBladeConfig` takes the place of PHP's `config/blade.php` and
`config/db-blade-compiler.php`. Set the section in the application's configuration hook; the
provider supplies it only when the application has not:

```rust
use std::time::Duration;
use oxblade_string::{DbOptions, Limits, laravel::{StringBladeConfig, StringBladeServiceProvider}};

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
`STRING_BLADE_CACHE_TIMEOUT`: a non-negative whole number of seconds.

```dotenv
STRING_BLADE_CACHE_TIMEOUT=600
```

A missing, empty or unreadable value gives the default of 300 seconds. Set zero explicitly
to disable reuse by time. Application configuration takes precedence over the environment.

## Application engine support

The provider registers its own engine to render in-memory templates. Rendering an in-memory
source through Laravel's application engine awaits upstream support in `laravel-rust`.

The engine the provider registers keeps its own registrations: it has no helpers, directives,
conditions or components beyond oxblade's built-ins, and nothing can be added to it after it is
built. To register any, leave out the provider, build an engine with `StringBlade::builder` as
in [Getting started](getting-started.md#register-what-templates-may-call), and register it in
the container from a provider of your own, as the same type, `StringBlade<FilesystemLoader>`.
