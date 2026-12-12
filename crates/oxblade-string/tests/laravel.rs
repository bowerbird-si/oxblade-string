//! Exercise the renderer supplied by Laravel for Rust.
#![cfg(feature = "laravel")]

use std::{borrow::Cow, fs, path::Path, sync::Arc, time::Duration};

use laravel::{Application, foundation::ApplicationBuilder};
use oxblade::loader::FilesystemLoader;
use oxblade_string::{
    DbOptions, DbTemplate, Limits, RestrictedBlade, StringBlade,
    laravel::{StringBladeConfig, StringBladeServiceProvider},
};
use serde_json::json;

fn application(root: &Path) -> ApplicationBuilder {
    Application::configure()
        .for_testing(root)
        .with_providers(|providers| {
            providers.add(StringBladeServiceProvider::new());
        })
}

#[tokio::test]
async fn provider_resolves_one_shared_renderer_that_renders_strings() {
    let root = tempfile::tempdir().unwrap();
    let app = application(root.path()).create();
    app.boot().await.unwrap();

    let blade: Arc<StringBlade<FilesystemLoader>> =
        app.resolve::<StringBlade<FilesystemLoader>>().await.into();
    let same = app.resolve::<StringBlade<FilesystemLoader>>().await.into();
    assert!(Arc::ptr_eq(&blade, &same));
    assert_eq!(
        blade
            .render_str("Hello {{ name }}", &json!({"name": "<Ada>"}))
            .unwrap(),
        "Hello &lt;Ada&gt;"
    );
}

#[tokio::test]
async fn provider_resolves_one_shared_restricted_renderer() {
    let root = tempfile::tempdir().unwrap();
    let app = Application::configure()
        .for_testing(root.path())
        .with_providers(|providers| {
            providers.add(StringBladeServiceProvider::new().with_restricted());
        })
        .create();
    app.boot().await.unwrap();

    let blade: Arc<RestrictedBlade> = app.resolve::<RestrictedBlade>().await.into();
    let same = app.resolve::<RestrictedBlade>().await.into();
    assert!(Arc::ptr_eq(&blade, &same));
    assert_eq!(
        blade
            .render_str("{{ name }}", &json!({ "name": "<Ada>" }))
            .unwrap(),
        "&lt;Ada&gt;"
    );
    assert!(
        blade
            .render_str("{!! name !!}", &json!({ "name": "<Ada>" }))
            .is_err()
    );
}

#[tokio::test]
async fn provider_preserves_an_existing_restricted_renderer_binding() {
    use laravel::container::Registrar;
    use laravel::foundation::ServiceProvider;

    struct CustomRestrictedProvider(Arc<RestrictedBlade>);

    impl ServiceProvider for CustomRestrictedProvider {
        fn register(&self, app: &mut Registrar) {
            app.instance_as(Arc::clone(&self.0));
        }
    }

    let root = tempfile::tempdir().unwrap();
    let custom = Arc::new(RestrictedBlade::new());
    let app = Application::configure()
        .for_testing(root.path())
        .with_providers({
            let custom = Arc::clone(&custom);
            move |providers| {
                providers.add(CustomRestrictedProvider(custom));
                providers.add(StringBladeServiceProvider::new());
            }
        })
        .create();
    app.boot().await.unwrap();

    let resolved: Arc<RestrictedBlade> = app.resolve::<RestrictedBlade>().await.into();
    assert!(Arc::ptr_eq(&resolved, &custom));
}

struct Page {
    body: &'static str,
}

impl DbTemplate for Page {
    fn field(&self, name: &str) -> Option<Cow<'_, str>> {
        (name == "body").then_some(Cow::Borrowed(self.body))
    }

    fn table(&self) -> Cow<'_, str> {
        "pages".into()
    }

    fn id(&self) -> Cow<'_, str> {
        "4".into()
    }

    fn updated_at(&self) -> Option<i64> {
        None
    }
}

#[tokio::test]
async fn provider_renders_the_configured_model_field() {
    let root = tempfile::tempdir().unwrap();
    let app = application(root.path())
        .with_config(|config, _| {
            let db = DbOptions::default()
                .with_default_field("body")
                .unwrap()
                .with_cache(true);
            config.set(StringBladeConfig::default().with_db(db));
        })
        .create();
    app.boot().await.unwrap();

    let blade = app.resolve::<StringBlade<FilesystemLoader>>().await;
    let page = Page {
        body: "Page {{ title }}",
    };
    assert!(blade.db_options().cache());
    assert_eq!(
        blade.render_db(&page, &json!({"title": "Welcome"})).unwrap(),
        "Page Welcome"
    );
}

#[tokio::test]
async fn provider_includes_views_from_the_application_resource_path() {
    let root = tempfile::tempdir().unwrap();
    let views = root.path().join("resources/views/partials");
    fs::create_dir_all(&views).unwrap();
    fs::write(views.join("greeting.blade.html"), "Hello {{ name }}").unwrap();
    let app = application(root.path()).create();
    app.boot().await.unwrap();

    let blade = app.resolve::<StringBlade<FilesystemLoader>>().await;
    assert_eq!(
        blade
            .render_str("<p>@include('partials.greeting')</p>", &json!({"name": "Ada"}))
            .unwrap(),
        "<p>Hello Ada</p>"
    );
}

#[tokio::test]
async fn application_config_overrides_environment_defaults_and_sets_limits() {
    let root = tempfile::tempdir().unwrap();
    let app = application(root.path())
        .with_env("STRING_BLADE_CACHE_TIMEOUT", "45")
        .with_config(|config, _| {
            let limits = Limits::default().with_template_bytes(64).unwrap();
            let settings = StringBladeConfig::default()
                .with_cache_timeout(Duration::from_secs(90))
                .with_limits(limits);
            config.set(settings);
        })
        .create();
    app.boot().await.unwrap();

    let blade = app.resolve::<StringBlade<FilesystemLoader>>().await;
    assert_eq!(blade.cache_options().default_expires(), Duration::from_secs(90));
    assert_eq!(blade.limits().template_bytes(), 64);
}

#[tokio::test]
async fn environment_variable_sets_reuse_time_when_application_has_no_override() {
    let root = tempfile::tempdir().unwrap();
    for (value, seconds) in [("45", 45), ("0", 0), ("invalid", 300)] {
        let app = application(root.path())
            .with_env("STRING_BLADE_CACHE_TIMEOUT", value)
            .create();
        app.boot().await.unwrap();

        let blade = app.resolve::<StringBlade<FilesystemLoader>>().await;
        assert_eq!(
            blade.cache_options().default_expires(),
            Duration::from_secs(seconds),
            "{value:?}"
        );
    }
}
