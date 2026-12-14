//! The engine on its own: rendering, limits, errors, the cache, registrations and models.

use std::{borrow::Cow, error::Error, sync::Arc, time::Duration};

use oxblade::{
    engine::RequestContext,
    loader::{FilesystemLoader, MemoryLoader},
    value::Value,
};
use oxblade_string::{
    CacheOptions, DbOptions, DbTemplate, ErrorKind, LimitKind, Limits, StepClock, StringBlade,
    StringTemplate, db_cache_key,
};
use serde_json::json;

fn blade() -> Result<StringBlade<MemoryLoader>, Box<dyn Error>> {
    StringBlade::builder(MemoryLoader::new())
        .build()
        .map_err(Into::into)
}

#[test]
fn escapes_data_and_names_php() -> Result<(), Box<dyn Error>> {
    let blade = blade()?;
    assert_eq!(
        blade.render_str("Hello {{ name }}", &json!({ "name": "<Ada>&" }))?,
        "Hello &lt;Ada&gt;&amp;"
    );
    // PHP: the compiled file is named after md5 of the template when no key is given.
    let template = StringTemplate::new("Hi {{ $name }}");
    assert_eq!(template.effective_cache_key(), "f92365e75fd8163c8bcd82ee0914e251");
    assert_eq!(template.cache_key(), None);
    assert_eq!(template.ref_key(), None);
    Ok(())
}

#[test]
fn markup_prints_as_it_is_and_plain_data_never_does() -> Result<(), Box<dyn Error>> {
    let blade = blade()?;
    let template = StringTemplate::new("{{ body }}|{!! body !!}");
    let data = json!({ "body": "<b>ready</b>", "plain": "<i>data</i>" });
    // PHP: an HtmlString prints as it is; a raw echo prints any string raw.
    let html = blade.render_with_markup(&template, &data, &[("body", "<b>ready</b>")])?;
    assert_eq!(html, "<b>ready</b>|<b>ready</b>");
    // PHP's raw echo prints any string. Here it prints a field the application declared
    // markup, and stops on plain data.
    let error = blade.render_str("A{!! plain !!}B", &data).unwrap_err();
    assert!(error.to_string().contains("raw echo requires trusted HTML"));
    assert!(matches!(error.kind, ErrorKind::Render(_)));
    Ok(())
}

#[test]
fn the_request_supplies_session_errors_user_and_environment() -> Result<(), Box<dyn Error>> {
    let blade = blade()?;
    let data = json!({});
    let token = "t0k3n".to_owned();
    let session_json = json!({ "cart": 2 });
    let errors = json!({ "email": ["Invalid address"] });
    let request = RequestContext::default()
        .with_session(
            [
                ("_token".to_owned(), Value::string(token.clone())),
                ("cart".to_owned(), Value::Json(&session_json["cart"])),
            ]
            .into_iter()
            .collect(),
        )
        .with_errors(
            [("default".to_owned(), Value::Json(&errors))]
                .into_iter()
                .collect(),
        )
        .with_environment("local");
    let html = blade.render_with_request(
        &StringTemplate::new(
            "@csrf|@env('local') local @else production @endenv|@error('email') {{ message }} @enderror|{{ session('cart') }}",
        ),
        &data,
        &request,
    )?;
    assert_eq!(
        html,
        format!(
            "<input type=\"hidden\" name=\"_token\" value=\"{token}\" autocomplete=\"off\">| local | Invalid address |2"
        )
    );
    // Without a request there is no session, so a CSRF field cannot be built.
    let error = blade.render_str("@csrf", &data).unwrap_err();
    assert!(error.to_string().contains("CSRF requires a session token"));
    Ok(())
}

#[test]
fn includes_and_layouts_resolve_through_the_loader() -> Result<(), Box<dyn Error>> {
    let views = tempfile::tempdir()?;
    std::fs::create_dir_all(views.path().join("layouts"))?;
    std::fs::create_dir_all(views.path().join("partials"))?;
    std::fs::write(
        views.path().join("layouts/app.blade.html"),
        "<main>@yield('body')</main>",
    )?;
    std::fs::write(views.path().join("partials/row.blade.html"), "[{{ label }}]")?;
    let blade = StringBlade::builder(FilesystemLoader::new(views.path())).build()?;
    let html = blade.render_str(
        "@extends('layouts.app')\n@section('body')\n@include('partials.row', { label: 'child' })\n@endsection",
        &json!({}),
    )?;
    assert_eq!(html, "<main>[child]</main>");

    let error = blade.render_str("@include('nope')", &json!({})).unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Load(_)));
    assert!(
        error
            .engine_error()
            .is_some_and(|error| error.message.contains("view not found"))
    );
    // A template cannot include itself by the engine's root name: the root is served once.
    let error = blade.render_str("@include('<string>')", &json!({})).unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Load(_)));
    Ok(())
}

#[test]
fn template_and_data_limits_hold_before_any_rendering() -> Result<(), Box<dyn Error>> {
    let blade = StringBlade::builder(MemoryLoader::new())
        .limits(
            Limits::default()
                .with_template_bytes(16)
                .unwrap()
                .with_data_bytes(24)
                .unwrap(),
        )
        .build()?;
    let error = blade.render_str("x".repeat(17).as_str(), &json!({})).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::TemplateBytes));
    // A large value is refused before the template is compiled or run.
    let error = blade
        .render_str("{{ nothing }}", &json!({ "pad": "p".repeat(40) }))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::DataBytes));

    let mut deep = json!(0);
    for _ in 0..70 {
        deep = json!([deep]);
    }
    let roomy = StringBlade::builder(MemoryLoader::new()).build()?;
    let error = roomy.render_str("ok", &json!({ "deep": deep })).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::DataDepth));

    // The data must be an object.
    let error = blade.render_str("ok", &json!([1])).unwrap_err();
    assert!(matches!(error.kind, ErrorKind::InvalidData(_)));
    // Zero limits are refused where they are set.
    assert!(Limits::default().with_data_bytes(0).is_err());
    assert!(CacheOptions::default().with_max_entries(0).is_err());
    Ok(())
}

#[test]
fn engine_budgets_end_a_run_that_does_not_finish() -> Result<(), Box<dyn Error>> {
    let blade = StringBlade::builder(MemoryLoader::new())
        .limits(
            Limits::default()
                .with_iterations(1000)
                .unwrap()
                .with_output_bytes(4096)
                .unwrap(),
        )
        .build()?;
    let data = json!({ "go": true });
    let error = blade.render_str("@while(go) x @endwhile", &data).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::Render));
    assert!(error.to_string().contains("limit"), "{error}");
    let error = blade
        .render_str(
            "@for(i in 0..1000) 0123456789012345678901234567890123456789 @endfor",
            &json!({}),
        )
        .unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Limit(LimitKind::Render)));
    assert!(error.to_string().contains("limit"));
    Ok(())
}

#[test]
fn errors_carry_their_kind_location_and_template() -> Result<(), Box<dyn Error>> {
    let clock = Arc::new(StepClock::at(10));
    let blade = StringBlade::builder(MemoryLoader::new()).clock(clock).build()?;
    let template = StringTemplate::new("A\nB {{ missing }}").with_ref_key("Email: welcome");
    let error = blade.render(&template, &json!({})).unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Render(_)));
    let message = error.engine_error().unwrap().to_string();
    assert!(
        message.contains("missing") && message.contains("<string>:2:"),
        "{message}"
    );
    let label = error.template.as_ref().unwrap();
    assert_eq!(label.ref_key.as_deref(), Some("Email: welcome"));
    assert_eq!(label.cache_key, template.effective_cache_key());
    assert!(
        error
            .to_string()
            .starts_with(&format!("string template {}: ", label.cache_key)),
        "{}",
        error
    );

    // PHP prints an unbalanced echo as text and cannot compile an unterminated directive;
    // here both are compile errors with their location.
    let error = blade.render_str("x {{ name", &json!({})).unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Compile(_)));
    assert!(
        error
            .engine_error()
            .unwrap()
            .to_string()
            .contains("unclosed echo")
    );
    let error = blade.render_str("@if(true)unclosed", &json!({})).unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Compile(_)));
    // PHP blocks do not exist here.
    let error = blade.render_str("@php echo 1; @endphp", &json!({})).unwrap_err();
    assert!(
        error
            .engine_error()
            .unwrap()
            .to_string()
            .contains("PHP is not supported")
    );
    Ok(())
}

#[test]
fn a_reused_key_never_serves_the_old_template() -> Result<(), Box<dyn Error>> {
    // PHP renders "first" twice under one key until the TTL ends (fixtures:
    // string.options.ttl-fresh). The port checks the content of the key.
    let clock = Arc::new(StepClock::at(1_000));
    let blade = StringBlade::builder(MemoryLoader::new())
        .clock(clock.clone())
        .cache(CacheOptions::default().with_default_expires(Duration::from_secs(600)))
        .build()?;
    let key = |source: &str| StringTemplate::new(source).with_cache_key("page");
    assert_eq!(blade.render(&key("first"), &json!({}))?, "first");
    assert_eq!(blade.render(&key("second"), &json!({}))?, "second");
    // Back to the first content inside the TTL: PHP would have to compile it again, and so
    // does the port, because the key now holds "second".
    assert_eq!(blade.render(&key("first"), &json!({}))?, "first");

    // The TTL of the template wins over the engine's default: zero compiles every time and
    // a changed template is seen at once.
    let zero = StringTemplate::new("v1")
        .with_cache_key("zero")
        .with_expires_after(Duration::ZERO);
    assert_eq!(blade.render(&zero, &json!({}))?, "v1");
    clock.advance(0);
    assert_eq!(
        blade.render(&StringTemplate::new("v2").with_cache_key("zero"), &json!({}))?,
        "v2"
    );

    // A forced recompile ignores the TTL.
    blade.set_force_recompile(true);
    assert!(blade.force_recompile());
    assert_eq!(blade.render(&key("third"), &json!({}))?, "third");
    blade.set_force_recompile(false);
    Ok(())
}

#[test]
fn a_key_expires_after_its_time() -> Result<(), Box<dyn Error>> {
    let clock = Arc::new(StepClock::at(1_000));
    let blade = StringBlade::builder(MemoryLoader::new())
        .clock(clock)
        .cache(CacheOptions::default().with_default_expires(Duration::from_secs(100)))
        .build()?;
    let template = StringTemplate::new("v1").with_cache_key("k");
    assert_eq!(blade.render(&template, &json!({}))?, "v1");
    let next = StringTemplate::new("v2").with_cache_key("k");
    assert_eq!(blade.render(&next, &json!({}))?, "v2");
    // The engine default is what PHP's config gives: 300 seconds when nothing is set.
    assert_eq!(
        CacheOptions::default().default_expires(),
        Duration::from_secs(300)
    );
    Ok(())
}

#[test]
fn a_small_cache_still_renders_every_template() -> Result<(), Box<dyn Error>> {
    let blade = StringBlade::builder(MemoryLoader::new())
        .cache(
            CacheOptions::default()
                .with_max_entries(1)
                .unwrap()
                .with_max_bytes(8)
                .unwrap(),
        )
        .build()?;
    for (key, text) in [("a", "A"), ("b", "B"), ("a", "A"), ("c", "C"), ("b", "B")] {
        let template = StringTemplate::new(text).with_cache_key(key);
        assert_eq!(blade.render(&template, &json!({}))?, text);
    }
    assert_eq!(blade.cache_options().max_entries(), 1);
    Ok(())
}

#[test]
fn registrations_reach_the_template() -> Result<(), Box<dyn Error>> {
    let blade = StringBlade::builder(MemoryLoader::new())
        .helper(
            "greet",
            Arc::new(|args| Ok(Value::string(format!("Hi {}", args[0].as_str().unwrap_or(""))))),
        )
        .unwrap()
        .directive("note", "<em>{{ {0} }}</em>")
        .unwrap()
        .directive_fn("tick", |_args, out, _| out.raw("t"))
        .unwrap()
        .condition("open", |hour: i64| hour < 18)
        .unwrap()
        .component_prefix("badge", |_, suffix, _, out| {
            out.raw("<b>")?;
            out.escaped(suffix)?;
            out.raw("</b>")?;
            Ok(oxblade::extend::PrefixComponentRender::Direct)
        })
        .unwrap()
        .build()?;
    let data = json!({ "who": "<Ada>", "hour": 12, "n": 2 });
    let html = blade.render_str(
        "{{ greet(who) }}|@note(n)|@tick|@open(hour) open @else closed @endopen|<x-badge-new/>",
        &data,
    )?;
    assert_eq!(html, "Hi &lt;Ada&gt;|<em>2</em>|t| open |<b>new</b>");

    // A name that is empty, too long, or not an identifier is refused.
    let builder = StringBlade::builder(MemoryLoader::new());
    assert!(builder.helper("", Arc::new(|_| Ok(Value::Null))).is_err());
    let builder = StringBlade::builder(MemoryLoader::new());
    assert!(
        builder
            .helper("not a name", Arc::new(|_| Ok(Value::Null)))
            .is_err()
    );
    let builder = StringBlade::builder(MemoryLoader::new());
    assert!(
        builder
            .helper(&"x".repeat(65), Arc::new(|_| Ok(Value::Null)))
            .is_err()
    );
    Ok(())
}

#[test]
fn a_helper_may_render_on_another_engine() -> Result<(), Box<dyn Error>> {
    // A nested render keeps its own record: the outer template is still the root after it.
    let outer: StringBlade<MemoryLoader> = StringBlade::builder(MemoryLoader::new()).build()?;
    let inner = Arc::new(outer);
    let blade = StringBlade::builder(MemoryLoader::new())
        .helper(
            "partial",
            Arc::new(move |_args| {
                let html = inner
                    .render_str("[{{ name }}]", &json!({ "name": "in" }))
                    .map_err(|error| {
                        oxblade::error::Error::new(oxblade::error::ErrorKind::Render, error.to_string(), None)
                    })?;
                Ok(Value::string(html))
            }),
        )
        .unwrap()
        .build()?;
    assert_eq!(
        blade.render_str("{{ partial() }} and {{ name }}", &json!({ "name": "out" }))?,
        "[in] and out"
    );
    Ok(())
}

#[test]
fn threads_render_their_own_templates() -> Result<(), Box<dyn Error>> {
    let blade = Arc::new(
        StringBlade::builder(MemoryLoader::new())
            .cache(CacheOptions::default().with_max_entries(1).unwrap())
            .build()?,
    );
    let handles: Vec<_> = (0..8)
        .map(|thread| {
            let blade = Arc::clone(&blade);
            std::thread::spawn(move || {
                (0..50)
                    .map(|round| {
                        let source = format!("t{thread} r{round}");
                        let key = format!("k{}", round % 2);
                        let template = StringTemplate::new(source.as_str()).with_cache_key(key.as_str());
                        blade.render(&template, &json!({})).unwrap()
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    for (thread, results) in handles.into_iter().enumerate() {
        for (round, html) in results.join().unwrap().into_iter().enumerate() {
            assert_eq!(html, format!("t{thread} r{round}"));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Page {
    id: i64,
    updated_at: Option<i64>,
    fields: &'static [(&'static str, &'static str)],
}

impl DbTemplate for Page {
    fn field(&self, name: &str) -> Option<Cow<'_, str>> {
        self.fields
            .iter()
            .find(|(field, _)| *field == name)
            .map(|(_, value)| Cow::Borrowed(*value))
    }

    fn table(&self) -> Cow<'_, str> {
        Cow::Borrowed("templates")
    }

    fn id(&self) -> Cow<'_, str> {
        Cow::Owned(self.id.to_string())
    }

    fn updated_at(&self) -> Option<i64> {
        self.updated_at
    }
}

#[test]
fn a_model_field_renders_with_only_the_data_in_scope() -> Result<(), Box<dyn Error>> {
    let blade = blade()?;
    let page = Page {
        id: 4,
        updated_at: None,
        fields: &[("content", "Hello {{ name }}"), ("excerpt", "Short {{ name }}")],
    };
    // PHP: DbView::make($model, $data). Only $data is in scope; the model's id is not.
    let html = blade.render_db(&page, &json!({ "name": "Ada" }))?;
    assert_eq!(html, "Hello Ada");
    // PHP throws "Undefined variable $id" for the same template.
    let id_page = Page {
        fields: &[("content", "#{{ id }}")],
        ..page
    };
    let error = blade.render_db(&id_page, &json!({})).unwrap_err();
    assert!(
        error
            .engine_error()
            .is_some_and(|error| error.message.contains("undefined variable"))
    );
    assert_eq!(
        blade.render_db_field(&page, "excerpt", &json!({ "name": "Ada" }))?,
        "Short Ada"
    );
    // PHP: getCompiledPath($model) is md5('db_templates_content_4').
    assert_eq!(
        db_cache_key("templates", "content", "4"),
        "55c8e33b9b273e71dbd28f9918bb99b2"
    );
    assert_eq!(blade.db_options(), &DbOptions::default());

    // PHP renders an empty string for a field the model lacks. The port refuses.
    let error = blade.render_db_field(&page, "missing", &json!({})).unwrap_err();
    assert_eq!(
        error.kind,
        ErrorKind::MissingField {
            field: "missing".to_owned()
        }
    );

    let custom = StringBlade::builder(MemoryLoader::new())
        .db_options(
            DbOptions::default()
                .with_default_field("excerpt")
                .unwrap()
                .with_cache(true),
        )
        .build()?;
    assert_eq!(custom.render_db(&page, &json!({ "name": "Bo" }))?, "Short Bo");
    assert!(custom.db_options().cache());
    assert!(DbOptions::default().with_default_field("").is_err());
    Ok(())
}

#[test]
fn database_templates_render_the_same_with_the_cache_on_or_off() -> Result<(), Box<dyn Error>> {
    let clock = Arc::new(StepClock::at(1_700_000_000));
    let page = Page {
        id: 7,
        updated_at: Some(1_600_000_000),
        fields: &[("content", "v1 {{ n }}")],
    };
    for cache in [false, true] {
        let blade = StringBlade::builder(MemoryLoader::new())
            .clock(clock.clone())
            .db_options(DbOptions::default().with_cache(cache))
            .build()?;
        assert_eq!(blade.render_db(&page, &json!({ "n": 1 }))?, "v1 1");
        // PHP rewrites its file on every render, so changed content is always seen.
        let edited = Page {
            fields: &[("content", "v2 {{ n }}")],
            ..page
        };
        assert_eq!(blade.render_db(&edited, &json!({ "n": 2 }))?, "v2 2");
    }
    Ok(())
}

#[test]
fn registrations_reach_a_model_field() -> Result<(), Box<dyn Error>> {
    // PHP: the database compiler copies the application compiler's directives when it is
    // constructed, so a directive registered before the first render is seen.
    let blade = StringBlade::builder(MemoryLoader::new())
        .directive("shout", "{{ {0} }}!")
        .unwrap()
        .build()?;
    let page = Page {
        id: 7,
        updated_at: None,
        fields: &[("content", "@shout(word)")],
    };
    assert_eq!(blade.render_db(&page, &json!({ "word": "loud" }))?, "loud!");
    Ok(())
}

/// The engine a helper runs on can render too: the nested render keeps its own record, and
/// the outer template is still the root after it.
#[test]
fn a_helper_may_render_on_the_engine_it_runs_on() -> Result<(), Box<dyn Error>> {
    use std::sync::OnceLock;

    let engine: Arc<OnceLock<Arc<StringBlade<MemoryLoader>>>> = Arc::new(OnceLock::new());
    let helper_engine = Arc::clone(&engine);
    let blade = Arc::new(
        StringBlade::builder(MemoryLoader::new())
            .helper(
                "partial",
                Arc::new(move |_args| {
                    let blade = helper_engine.get().expect("the engine is built");
                    let html = blade
                        .render_str("[{{ name }}]", &json!({ "name": "in" }))
                        .map_err(|error| {
                            oxblade::error::Error::new(
                                oxblade::error::ErrorKind::Render,
                                error.to_string(),
                                None,
                            )
                        })?;
                    Ok(Value::string(html))
                }),
            )
            .unwrap()
            .build()?,
    );
    let _ = engine.set(Arc::clone(&blade));
    assert_eq!(
        blade.render_str("{{ partial() }} and {{ name }}", &json!({ "name": "out" }))?,
        "[in] and out"
    );
    // The nested template and the outer one were each compiled once.
    assert_eq!(blade.compiles(), 2);
    Ok(())
}

/// The translation directives print what they translate as markup, as Laravel's do, and a
/// missing translation is the key itself. The same call in an expression is escaped.
#[test]
fn translation_directives_print_markup_and_expressions_are_escaped() -> Result<(), Box<dyn Error>> {
    let blade = blade()?;
    let data = json!({ "text": "<b>x</b>", "n": 2 });
    assert_eq!(blade.render_str("@lang(text)", &data)?, "<b>x</b>");
    assert_eq!(blade.render_str("@choice(text, n)", &data)?, "<b>x</b>");
    assert_eq!(blade.render_str("{{ __(text) }}", &data)?, "&lt;b&gt;x&lt;/b&gt;");
    Ok(())
}

/// The helper of the guide reads its first argument, and nothing else.
#[test]
fn a_helper_reads_its_first_argument() -> Result<(), Box<dyn Error>> {
    let blade = StringBlade::builder(MemoryLoader::new())
        .helper(
            "greet",
            Arc::new(|args| {
                let name = args.first().and_then(|value| value.as_str()).unwrap_or("");
                Ok(Value::string(format!("Hi {name}")))
            }),
        )?
        .build()?;
    assert_eq!(blade.render_str("{{ greet('Ada') }}", &json!({}))?, "Hi Ada");
    assert_eq!(blade.render_str("{{ greet() }}", &json!({}))?, "Hi ");
    Ok(())
}

/// The engine's compiler runs the echo-source transforms an application registers. One of
/// them may render on this thread, on another engine of this crate and on the one being
/// compiled: nothing of the render in progress is held while the compiler runs.
#[test]
fn an_echo_source_transform_may_render_while_a_template_compiles() -> Result<(), Box<dyn Error>> {
    use std::sync::OnceLock;

    use oxblade::region::Registration;

    let other: StringBlade<MemoryLoader> = StringBlade::builder(MemoryLoader::new()).build()?;
    let own: Arc<OnceLock<Arc<StringBlade<MemoryLoader>>>> = Arc::new(OnceLock::new());
    let slot = Arc::clone(&own);
    let blade = Arc::new(
        StringBlade::builder(MemoryLoader::new())
            .extend(|builder| {
                builder.echo_source(Registration::new("test.partial", "1"), move |source| {
                    // The nested templates echo `m`, which this transform leaves alone.
                    let render = |html: Result<String, oxblade_string::Error>| {
                        html.map_err(|error| {
                            oxblade::error::Error::new(
                                oxblade::error::ErrorKind::Render,
                                error.to_string(),
                                None,
                            )
                        })
                    };
                    let html = if source.trim() == "n" {
                        let one = render(other.render_str("[{{ m }}]", &json!({ "m": 1 })))?;
                        let two = render(
                            slot.get()
                                .expect("the engine is built")
                                .render_str("<{{ m }}>", &json!({ "m": 2 })),
                        )?;
                        format!("{one}{two}")
                    } else {
                        String::new()
                    };
                    Ok((!html.is_empty()).then_some(format!("'{html}'")))
                })
            })?
            .build()?,
    );
    let _ = own.set(Arc::clone(&blade));
    // The transform's text becomes the echo's expression, so the outer echo escapes it.
    assert_eq!(blade.render_str("{{ n }}", &json!({ "n": 9 }))?, "[1]&lt;2&gt;");
    Ok(())
}

/// What prints without escaping on this engine, as `docs/security.md` lists it.
#[test]
fn what_prints_without_escaping() -> Result<(), Box<dyn Error>> {
    let blade = blade()?;
    let data = json!({ "s": "<b>x</b>", "n": null });
    // The encoders, as directives and as expressions: encoded text, with `<` protected.
    let encoded = "\"\\u003Cb\\u003Ex\\u003C\\/b\\u003E\"";
    assert_eq!(blade.render_str("@json(s)", &data)?, encoded);
    assert_eq!(blade.render_str("{{ json(s) }}", &data)?, encoded);
    assert_eq!(
        blade.render_str("{{ js(s) }}", &data)?,
        "'\\u003Cb\\u003Ex\\u003C\\/b\\u003E'"
    );
    // A raw echo of null prints nothing; of any other plain value it is an error.
    assert_eq!(blade.render_str("{!! n !!}", &data)?, "");
    assert!(blade.render_str("{!! s !!}", &data).is_err());
    // A declared field prints as markup through all three echoes; plain data through none.
    let template = StringTemplate::new("{!! s !!}|{{{ s }}}|{{ s }}");
    assert_eq!(
        blade.render_with_markup(&template, &data, &[("s", "<i>m</i>")])?,
        "<i>m</i>|<i>m</i>|<i>m</i>"
    );
    assert_eq!(blade.render_str("{{{ s }}}", &data)?, "&lt;b&gt;x&lt;/b&gt;");
    // Explicit JSON flags can leave a tag untouched. Js::from always adds Laravel's flags.
    assert_eq!(
        blade.render_str("@json(s, ['unescaped_slashes'])", &data)?,
        r#""<b>x</b>""#
    );
    assert_eq!(
        blade.render_str("{{ json(s, ['unescaped_slashes']) }}", &data)?,
        r#""<b>x</b>""#
    );
    assert_eq!(
        blade.render_str("@js(s, ['unescaped_slashes'])", &data)?,
        r"'\u003Cb\u003Ex\u003C/b\u003E'"
    );
    assert_eq!(
        blade.render_str("{{ js(s, ['unescaped_slashes']) }}", &data)?,
        r"'\u003Cb\u003Ex\u003C/b\u003E'"
    );

    let request = RequestContext::default().with_session(
        [
            ("trusted".to_owned(), Value::html("<i>trusted</i>")),
            ("plain".to_owned(), Value::string("<i>plain</i>")),
        ]
        .into_iter()
        .collect(),
    );
    let template = StringTemplate::new("{{ session('trusted') }}|{{ session('plain') }}");
    assert_eq!(
        blade.render_with_request(&template, &data, &request)?,
        "<i>trusted</i>|&lt;i&gt;plain&lt;/i&gt;"
    );

    for n in [u64::MAX, 9_223_372_036_854_775_808] {
        assert_eq!(blade.render_str("{{ n }}", &json!({ "n": n }))?, n.to_string());
    }
    Ok(())
}

/// A condition is a boolean, where PHP decides by truthiness. `@isset` and `@empty` keep
/// PHP's meaning.
#[test]
fn conditions_are_booleans() -> Result<(), Box<dyn Error>> {
    let blade = blade()?;
    let data = json!({ "items": [1], "name": "x", "n": 0, "zero": "0" });
    for (template, got) in [
        ("@if(items)y @endif", "list"),
        ("@if(name)y @endif", "string"),
        ("@unless(n)y @endunless", "i64"),
    ] {
        let error = blade.render_str(template, &data).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Render(_)), "{template}");
        assert!(
            error.to_string().contains(&format!("expected bool, got {got}")),
            "{error}"
        );
    }
    assert_eq!(
        blade.render_str("@if(items.len() > 0)y @else n @endif", &data)?,
        "y "
    );
    assert_eq!(blade.render_str("@if(name != '')y @else n @endif", &data)?, "y ");
    // PHP: a string is false when it is empty or "0".
    assert_eq!(
        blade.render_str("@if(zero != '' && zero != '0')y @else n @endif", &data)?,
        "n "
    );
    assert_eq!(
        blade.render_str("@if(name != '' && name != '0')y @else n @endif", &data)?,
        "y "
    );
    assert_eq!(blade.render_str("@if(n != 0)y @else n @endif", &data)?, "n ");
    // PHP: empty([1]) is false, empty('0') and empty(0) are true, isset('x') is true.
    assert_eq!(blade.render_str("@empty(items)e @else n @endempty", &data)?, "n ");
    assert_eq!(blade.render_str("@empty(zero)e @else n @endempty", &data)?, "e ");
    assert_eq!(blade.render_str("@empty(n)e @else n @endempty", &data)?, "e ");
    assert_eq!(blade.render_str("@isset(name)y @else n @endisset", &data)?, "y ");
    Ok(())
}

/// A helper's name is one identifier: any other spelling would not parse as a call.
#[test]
fn a_helper_name_reads_as_one_name() -> Result<(), Box<dyn Error>> {
    for name in ["two-words", "1st", ":x", "a:b", "", "a b"] {
        let error = StringBlade::builder(MemoryLoader::new())
            .helper(name, Arc::new(|_args| Ok(Value::string("x"))))
            .err()
            .expect("the name is refused");
        assert!(matches!(error.kind, ErrorKind::Config(_)), "{name:?}");
    }
    let blade = StringBlade::builder(MemoryLoader::new())
        .helper("greet_2", Arc::new(|_args| Ok(Value::string("x"))))
        .unwrap()
        .build()?;
    assert_eq!(blade.render_str("{{ greet_2() }}", &json!({}))?, "x");
    Ok(())
}

/// The request's user reaches `@auth` and `@guest`, which bind `auth_user` inside. `auth()`
/// is a PHP helper: there is no such function here.
#[test]
fn request_facts_reach_the_auth_directives() -> Result<(), Box<dyn Error>> {
    let blade = blade()?;
    let data = json!({});
    let user = json!({ "name": "Ada" });
    let template = StringTemplate::new("@auth[{{ auth_user.name }}]@endauth @guest guest @endguest");
    assert_eq!(
        blade.render_with_request(
            &template,
            &data,
            &RequestContext::default().with_user(Value::Json(&user))
        )?,
        "[Ada] "
    );
    assert_eq!(
        blade.render_with_request(&template, &data, &RequestContext::default())?,
        "guest "
    );
    let error = blade.render_str("{{ auth() }}", &data).unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Render(_)));
    Ok(())
}

/// A markup entry is charged its name, its text and one byte for its entry.
#[test]
fn markup_is_charged_its_name_its_text_and_its_entry() -> Result<(), Box<dyn Error>> {
    let data = json!({});
    let template = StringTemplate::new("{{ x }}");
    // `{}` is two bytes; the entry takes three more.
    let blade = StringBlade::builder(MemoryLoader::new())
        .limits(Limits::default().with_data_bytes(5).unwrap())
        .build()?;
    assert_eq!(blade.render_with_markup(&template, &data, &[("x", "y")])?, "y");
    let blade = StringBlade::builder(MemoryLoader::new())
        .limits(Limits::default().with_data_bytes(4).unwrap())
        .build()?;
    let error = blade
        .render_with_markup(&template, &data, &[("x", "y")])
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::DataBytes));
    Ok(())
}

/// PHP's variable syntax does not parse here, and a name without a value is a render error:
/// two failures with two messages.
#[test]
fn php_variable_syntax_is_a_compile_error() -> Result<(), Box<dyn Error>> {
    let blade = blade()?;
    let error = blade.render_str("{{ $name }}", &json!({})).unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Compile(_)));
    assert!(error.to_string().contains("expected an expression"), "{error}");
    let error = blade.render_str("{{ name }}", &json!({})).unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Render(_)));
    assert!(
        error.to_string().contains("undefined variable or constant"),
        "{error}"
    );
    Ok(())
}

#[test]
fn request_byte_limit_applies_before_render_and_on_cache_hits() -> Result<(), Box<dyn Error>> {
    let limits = Limits::default().with_request_bytes(7)?;
    let blade = StringBlade::builder(MemoryLoader::new()).limits(limits).build()?;
    let template = StringTemplate::new("@auth{{ auth_user }}@endauth");
    let data = json!({});
    let request = RequestContext::new().with_environment("dev");

    for user in ["é", "éa"] {
        let request = request.clone().with_user(Value::string(user));
        assert_eq!(blade.render_with_request(&template, &data, &request)?, user);
    }
    let request = request.with_user(Value::string("éé"));
    let error = blade.render_with_request(&template, &data, &request).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::RequestBytes));
    assert!(error.template.is_some());

    // Over-reserved sparse maps are rejected before cloning; deletion-sparse maps are compacted
    // to live entries while preserving host-only context attachments through render_with_request.
    let mut reserved = oxblade::value::ValueMap::with_capacity(4096);
    reserved.insert("k".into(), Value::string("ok"));
    let reserved_request = RequestContext::new().with_session(reserved);
    let tight_blade = StringBlade::builder(MemoryLoader::new())
        .limits(Limits::default().with_request_bytes(64)?)
        .build()?;
    let error = tight_blade
        .render_with_request(&template, &data, &reserved_request)
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::RequestBytes));

    #[derive(Debug)]
    struct HostNote(&'static str);

    let mut deleted = oxblade::value::ValueMap::new();
    for i in 0..128 {
        deleted.insert(format!("old{i}"), Value::Int(i));
    }
    for i in 1..128 {
        deleted.swap_remove(&format!("old{i}"));
    }
    let attached_request = RequestContext::new()
        .with_environment("dev")
        .with_old_input(deleted)
        .with_context_attachment(HostNote("host-ok"));
    let attached_blade = StringBlade::builder(MemoryLoader::new())
        .directive_fn("hostnote", |_, out, ctx| {
            let note = ctx
                .request()
                .context_attachment::<HostNote>()
                .map_or("missing", |note| note.0);
            out.escaped(note)
        })?
        .build()?;
    let attached_template = StringTemplate::new("@hostnote-{{ old('old0') }}");
    assert_eq!(
        attached_blade.render_with_request(&attached_template, &data, &attached_request)?,
        "host-ok-0"
    );
    Ok(())
}

#[test]
fn included_view_size_is_checked_before_parsing_for_each_lookup() -> Result<(), Box<dyn Error>> {
    let views = MemoryLoader::new()
        .view("under", "é")
        .view("exact", "éab")
        .view("plus_one", "abcde")
        .view("over", "{{ broken")
        .view("components.card", "{{ broken");
    let blade = StringBlade::builder(views)
        .limits(Limits::default().with_included_view_bytes(4)?)
        .build()?;
    let data = json!({});

    assert_eq!(blade.render_str("@include('under')", &data)?, "é");
    assert_eq!(blade.render_str("@includeIf('exact')", &data)?, "éab");
    assert_eq!(blade.render_str("@includeIf('missing')", &data)?, "");
    for root in [
        "@include('plus_one')",
        "@include('over')",
        "@includeIf('over')",
        "@extends('over')",
        "<x-card />",
    ] {
        let error = blade.render_str(root, &data).unwrap_err();
        assert_eq!(
            error.kind,
            ErrorKind::Limit(LimitKind::IncludedViewBytes),
            "{root}: {error}"
        );
    }

    let views = MemoryLoader::new()
        .view("nested", "@include('over')")
        .view("over", "é".repeat(10));
    let blade = StringBlade::builder(views)
        .limits(Limits::default().with_included_view_bytes(16)?)
        .build()?;
    let error = blade.render_str("@include('nested')", &data).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::IncludedViewBytes));
    Ok(())
}

#[test]
fn included_view_output_spends_the_renders_output_budget() -> Result<(), Box<dyn Error>> {
    let blade = StringBlade::builder(MemoryLoader::new().view("view", "{{ text }}"))
        .limits(Limits::default().with_output_bytes(128)?)
        .build()?;
    let root = "a @include('view')";
    assert_eq!(blade.render_str(root, &json!({"text": "ééx"}))?, "a ééx");
    let error = blade
        .render_str(root, &json!({"text": "é".repeat(65)}))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::Render));

    // Root and child each fit individually, while their combined output exceeds 128 bytes.
    let combined_root = format!("{} @include('view')", "r".repeat(80));
    let error = blade
        .render_str(&combined_root, &json!({"text": "c".repeat(60)}))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::Render));
    Ok(())
}
