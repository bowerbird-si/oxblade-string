//! The reuse rules on the render path: what compiles, what is reused, and when. A compile
//! is counted by the engine, so each test says how many it expects.

use std::{borrow::Cow, error::Error, sync::Arc, time::Duration};

use oxblade::loader::MemoryLoader;
use oxblade_string::{
    CacheOptions, Clock, DbOptions, DbTemplate, ErrorKind, LimitKind, StepClock, StringBlade, StringTemplate,
};
use serde_json::json;

const START: u64 = 1_000;

fn engine(ttl: u64, clock: Arc<StepClock>) -> Result<StringBlade<MemoryLoader>, Box<dyn Error>> {
    Ok(StringBlade::builder(MemoryLoader::new())
        .clock(Arc::clone(&clock) as Arc<dyn Clock>)
        .cache(CacheOptions::default().with_default_expires(Duration::from_secs(ttl)))
        .build()?)
}

fn a() -> StringTemplate {
    StringTemplate::new("A")
}

fn b() -> StringTemplate {
    StringTemplate::new("B")
}

#[test]
fn a_changed_template_is_compiled_and_an_unchanged_one_is_reused() -> Result<(), Box<dyn Error>> {
    let blade = engine(100, Arc::new(StepClock::at(START)))?;
    let data = json!({});
    assert_eq!(blade.render(&a(), &data)?, "A");
    assert_eq!(blade.compiles(), 1);
    assert_eq!(blade.render(&b(), &data)?, "B");
    assert_eq!(blade.compiles(), 2);
    assert_eq!(blade.render(&a(), &data)?, "A");
    assert_eq!(blade.render(&b(), &data)?, "B");
    assert_eq!(blade.compiles(), 2);
    Ok(())
}

#[test]
fn an_entry_is_reused_until_its_time_has_passed() -> Result<(), Box<dyn Error>> {
    let clock = Arc::new(StepClock::at(START));
    let blade = engine(100, Arc::clone(&clock))?;
    let data = json!({});
    blade.render(&a(), &data)?;
    blade.render(&b(), &data)?;
    assert_eq!(blade.compiles(), 2);
    // 99 seconds after the compile: fresh. On the 100th, PHP's time() >= filemtime + ttl holds.
    clock.advance(99);
    blade.render(&a(), &data)?;
    blade.render(&b(), &data)?;
    assert_eq!(blade.compiles(), 2);
    clock.advance(1);
    blade.render(&a(), &data)?;
    assert_eq!(blade.compiles(), 3);
    blade.render(&b(), &data)?;
    assert_eq!(blade.compiles(), 4);
    Ok(())
}

#[test]
fn a_template_s_own_time_overrides_the_engine_s() -> Result<(), Box<dyn Error>> {
    let clock = Arc::new(StepClock::at(START));
    let blade = engine(1_000, Arc::clone(&clock))?;
    let data = json!({});
    let short = StringTemplate::new("S").with_expires_after(Duration::from_secs(10));
    blade.render(&short, &data)?;
    blade.render(&a(), &data)?;
    assert_eq!(blade.compiles(), 2);
    clock.advance(10);
    blade.render(&short, &data)?;
    assert_eq!(blade.compiles(), 3);
    blade.render(&a(), &data)?;
    assert_eq!(blade.compiles(), 3);
    Ok(())
}

#[test]
fn zero_time_compiles_every_render() -> Result<(), Box<dyn Error>> {
    let blade = engine(1_000, Arc::new(StepClock::at(START)))?;
    let data = json!({ "n": 2 });
    // The same key for both: the one compiled last may not win.
    let first = StringTemplate::new("F{{ n }}")
        .with_cache_key("k")
        .with_expires_after(Duration::ZERO);
    let second = StringTemplate::new("S{{ n }}")
        .with_cache_key("k")
        .with_expires_after(Duration::ZERO);
    assert_eq!(blade.render(&first, &data)?, "F2");
    assert_eq!(blade.compiles(), 1);
    assert_eq!(blade.render(&second, &data)?, "S2");
    assert_eq!(blade.compiles(), 2);
    assert_eq!(blade.render(&first, &data)?, "F2");
    assert_eq!(blade.render(&second, &data)?, "S2");
    assert_eq!(blade.compiles(), 4);
    Ok(())
}

#[test]
fn force_compiles_again_until_it_is_switched_off() -> Result<(), Box<dyn Error>> {
    let blade = engine(1_000, Arc::new(StepClock::at(START)))?;
    let data = json!({});
    blade.render(&a(), &data)?;
    blade.render(&b(), &data)?;
    blade.set_force_recompile(true);
    assert!(blade.force_recompile());
    blade.render(&a(), &data)?;
    blade.render(&b(), &data)?;
    blade.render(&a(), &data)?;
    assert_eq!(blade.compiles(), 5);
    blade.set_force_recompile(false);
    blade.render(&b(), &data)?;
    blade.render(&a(), &data)?;
    assert_eq!(blade.compiles(), 5);
    Ok(())
}

/// oxblade keeps the program of the last template it rendered under `<string>`. A render of
/// byte-identical source takes that program without asking this crate, so it compiles
/// nothing: keys, reuse times and the force switch do not come into play. The result is the
/// same, as the program is.
#[test]
fn an_unchanged_template_may_be_served_without_a_compile() -> Result<(), Box<dyn Error>> {
    let blade = engine(1_000, Arc::new(StepClock::at(START)))?;
    let data = json!({});
    blade.set_force_recompile(true);
    assert_eq!(blade.render(&a(), &data)?, "A");
    assert_eq!(blade.render(&a(), &data)?, "A");
    assert_eq!(blade.render(&a(), &data)?, "A");
    assert_eq!(blade.compiles(), 1);
    // A different template in between makes the next render of the first one ask this crate.
    blade.render(&b(), &data)?;
    blade.render(&a(), &data)?;
    assert_eq!(blade.compiles(), 3);
    Ok(())
}

#[test]
fn a_failed_compile_is_not_kept_and_a_failed_render_keeps_its_program() -> Result<(), Box<dyn Error>> {
    let blade = engine(1_000, Arc::new(StepClock::at(START)))?;
    let data = json!({});
    let broken = StringTemplate::new("a\nb {{ name");
    for _ in 0..2 {
        let error = blade.render(&broken, &data).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Compile(_)));
        assert!(
            error.to_string().ends_with("unclosed echo at <string>:2:3"),
            "{error}"
        );
        blade.render(&a(), &data)?;
    }
    // Nothing was kept for the broken source: only "A" was compiled, once. After a failed
    // compile, oxblade still serves an unchanged template from its own program.
    assert_eq!(blade.compiles(), 1);
    // The program ran and failed: it is kept, as PHP keeps the compiled file it wrote, so
    // the second render of it compiles nothing.
    let failing = StringTemplate::new("x\n\n{{ missing }}");
    for _ in 0..2 {
        let error = blade.render(&failing, &data).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Render(_)));
        assert!(
            error
                .to_string()
                .ends_with("undefined variable or constant `missing` at <string>:3:4"),
            "{error}"
        );
        blade.render(&a(), &data)?;
    }
    assert_eq!(blade.compiles(), 2);
    Ok(())
}

#[test]
fn a_template_directive_follows_the_same_rule() -> Result<(), Box<dyn Error>> {
    let blade = StringBlade::builder(MemoryLoader::new())
        .directive("shout", "{{ {0} }}!")
        .unwrap()
        .cache(CacheOptions::default().with_default_expires(Duration::ZERO))
        .build()?;
    let data = json!({ "n": 4 });
    let first = StringTemplate::new("@shout(n) first");
    let second = StringTemplate::new("@shout(n) second");
    assert_eq!(blade.render(&first, &data)?, "4! first");
    assert_eq!(blade.render(&second, &data)?, "4! second");
    assert_eq!(blade.compiles(), 2);
    assert_eq!(blade.render(&first, &data)?, "4! first");
    assert_eq!(blade.compiles(), 3);
    Ok(())
}

#[test]
fn an_unkeyed_source_hook_reuses_only_unchanged_content() -> Result<(), Box<dyn Error>> {
    // oxblade compiles on every render of an engine with an unkeyed hook. This crate's rule
    // still holds: the same prepared content under a fresh key is reused.
    let blade = StringBlade::builder(MemoryLoader::new())
        .extend(|builder| builder.prepare_source(|source| source.replace("X", "Y")))
        .unwrap()
        .build()?;
    let data = json!({});
    let first = StringTemplate::new("X first");
    let second = StringTemplate::new("X second");
    assert_eq!(blade.render(&first, &data)?, "Y first");
    assert_eq!(blade.render(&second, &data)?, "Y second");
    assert_eq!(blade.compiles(), 2);
    assert_eq!(blade.render(&first, &data)?, "Y first");
    assert_eq!(blade.compiles(), 2);
    blade.set_force_recompile(true);
    blade.render(&second, &data)?;
    assert_eq!(blade.compiles(), 3);
    Ok(())
}

#[derive(Clone, Copy)]
struct Row {
    id: i64,
    body: &'static str,
    updated_at: Option<i64>,
}

impl DbTemplate for Row {
    fn field(&self, name: &str) -> Option<Cow<'_, str>> {
        (name == "body").then_some(Cow::Borrowed(self.body))
    }

    fn table(&self) -> Cow<'_, str> {
        "pages".into()
    }

    fn id(&self) -> Cow<'_, str> {
        self.id.to_string().into()
    }

    fn updated_at(&self) -> Option<i64> {
        self.updated_at
    }
}

#[test]
fn a_database_template_is_reused_until_its_row_is_newer() -> Result<(), Box<dyn Error>> {
    let clock = Arc::new(StepClock::at(START));
    let blade = StringBlade::builder(MemoryLoader::new())
        .clock(Arc::clone(&clock) as Arc<dyn Clock>)
        .db_options(
            DbOptions::default()
                .with_default_field("body")
                .unwrap()
                .with_cache(true),
        )
        .build()?;
    let data = json!({ "n": 5 });
    let one = Row {
        id: 1,
        body: "P1 {{ n }}",
        updated_at: Some(START as i64 - 10),
    };
    let two = Row {
        id: 2,
        body: "P2 {{ n }}",
        updated_at: None,
    };
    assert_eq!(blade.render_db(&one, &data)?, "P1 5");
    assert_eq!(blade.render_db(&two, &data)?, "P2 5");
    assert_eq!(blade.compiles(), 2);
    // The row is older than the entry, so the entry is reused.
    assert_eq!(blade.render_db(&one, &data)?, "P1 5");
    assert_eq!(blade.render_db(&two, &data)?, "P2 5");
    assert_eq!(blade.compiles(), 2);

    // A successful render dates the entry as of that render, as PHP rewrites its file.
    clock.advance(50);
    assert_eq!(blade.render_db(&one, &data)?, "P1 5");
    assert_eq!(blade.render_db(&two, &data)?, "P2 5");
    assert_eq!(blade.compiles(), 2);
    // A row updated before that render is still fresh for the entry. One updated at the
    // render's own second is newer than it: strtotime($updated_at) >= filemtime.
    let older = Row {
        updated_at: Some(START as i64 + 40),
        ..one
    };
    assert_eq!(blade.render_db(&older, &data)?, "P1 5");
    assert_eq!(blade.compiles(), 2);
    let newer = Row {
        updated_at: Some(START as i64 + 50),
        ..one
    };
    assert_eq!(blade.render_db(&two, &data)?, "P2 5");
    assert_eq!(blade.render_db(&newer, &data)?, "P1 5");
    assert_eq!(blade.compiles(), 3);
    // Without an updated_at a row is never expired.
    assert_eq!(blade.render_db(&two, &data)?, "P2 5");
    assert_eq!(blade.compiles(), 3);
    Ok(())
}

#[test]
fn the_cache_switch_off_compiles_every_render() -> Result<(), Box<dyn Error>> {
    let blade = StringBlade::builder(MemoryLoader::new())
        .db_options(DbOptions::default().with_default_field("body").unwrap())
        .build()?;
    let data = json!({ "n": 6 });
    let one = Row {
        id: 1,
        body: "P1 {{ n }}",
        updated_at: None,
    };
    let two = Row {
        id: 2,
        body: "P2 {{ n }}",
        updated_at: None,
    };
    blade.render_db(&one, &data)?;
    blade.render_db(&two, &data)?;
    blade.render_db(&one, &data)?;
    blade.render_db(&two, &data)?;
    assert_eq!(blade.compiles(), 4);
    Ok(())
}

#[test]
fn keys_and_sizes_are_checked_before_anything_reads_the_template() -> Result<(), Box<dyn Error>> {
    let blade = engine(1_000, Arc::new(StepClock::at(START)))?;
    let data = json!({});
    // The cache would hold every byte of a longer key.
    let error = blade
        .render(&StringTemplate::new("K").with_cache_key("k".repeat(2_000)), &data)
        .unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Config(_)));
    assert_eq!(blade.compiles(), 0);

    let limit = blade.limits().template_bytes();
    let over = "x".repeat(limit + 1);
    let error = blade
        .render(&StringTemplate::new(over.as_str()), &data)
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::TemplateBytes));
    // No key is derived from a template over the limit: that would hash all of it.
    let label = error.template.expect("the error names its template");
    assert_eq!(label.cache_key, "<too large>");
    assert!(label.ref_key.is_none());
    // A key that was given is named as it is.
    let error = blade
        .render(
            &StringTemplate::new(over.as_str())
                .with_cache_key("page")
                .with_ref_key("Email: welcome"),
            &data,
        )
        .unwrap_err();
    let label = error.template.expect("the error names its template");
    assert_eq!(label.cache_key, "page");
    assert_eq!(label.ref_key.as_deref(), Some("Email: welcome"));
    let error = blade.render_str(&over, &data).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::TemplateBytes));
    Ok(())
}

#[test]
fn an_oversized_model_field_is_refused_with_its_key() -> Result<(), Box<dyn Error>> {
    let blade = StringBlade::builder(MemoryLoader::new())
        .db_options(DbOptions::default().with_default_field("body").unwrap())
        .build()?;
    let limit = blade.limits().template_bytes();
    struct Big {
        source: String,
    }
    impl DbTemplate for Big {
        fn field(&self, name: &str) -> Option<Cow<'_, str>> {
            (name == "body").then_some(Cow::Borrowed(self.source.as_str()))
        }
        fn table(&self) -> Cow<'_, str> {
            "pages".into()
        }
        fn id(&self) -> Cow<'_, str> {
            "1".into()
        }
        fn updated_at(&self) -> Option<i64> {
            None
        }
    }
    let source = "y".repeat(limit + 1);
    let error = blade.render_db(&Big { source }, &json!({})).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Limit(LimitKind::TemplateBytes));
    let label = error.template.expect("the error names its template");
    assert!(label.cache_key.starts_with("db:"), "{}", label.cache_key);
    // A missing field is refused with the same label.
    let error = blade
        .render_db_field(
            &Big {
                source: String::new(),
            },
            "nope",
            &json!({}),
        )
        .unwrap_err();
    assert!(matches!(error.kind, ErrorKind::MissingField { .. }));
    assert!(error.template.is_some());
    Ok(())
}

#[test]
fn threads_rendering_one_key_never_mix_templates() -> Result<(), Box<dyn Error>> {
    // The reuse rule reads the key's entry once: the program a render gets is the one its
    // checks saw, whatever another thread stores under the key in between.
    let blade = Arc::new(engine(1_000, Arc::new(StepClock::at(START)))?);
    let handles: Vec<_> = (0..8)
        .map(|thread| {
            let blade = Arc::clone(&blade);
            std::thread::spawn(move || {
                for round in 0..400 {
                    let text = if (thread + round) % 2 == 0 { "X" } else { "Y" };
                    let template = StringTemplate::new(format!("{text}{{{{ n }}}}")).with_cache_key("shared");
                    let html = blade.render(&template, &json!({ "n": 0 })).unwrap();
                    assert_eq!(html, format!("{text}0"));
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().expect("no thread panicked");
    }
    Ok(())
}

#[test]
fn html_mode_survives_a_closure_in_extend() -> Result<(), Box<dyn Error>> {
    // `{{ }}` escapes. A closure cannot switch the engine to oxblade's plain-text mode.
    let blade = StringBlade::builder(MemoryLoader::new())
        .extend(|builder| builder.plain_text(true))
        .unwrap()
        .build()?;
    assert_eq!(
        blade.render_str("{{ n }}", &json!({ "n": "<b>&" }))?,
        "&lt;b&gt;&amp;"
    );
    Ok(())
}

#[test]
fn the_unchanged_root_program_does_not_refresh_a_db_entry() -> Result<(), Box<dyn Error>> {
    let clock = Arc::new(StepClock::at(START));
    let blade = StringBlade::builder(MemoryLoader::new())
        .clock(Arc::clone(&clock) as Arc<dyn Clock>)
        .db_options(DbOptions::default().with_default_field("body")?.with_cache(true))
        .build()?;
    let data = json!({});
    let row = Row {
        id: 1,
        body: "same template",
        updated_at: Some(START as i64 - 1),
    };
    assert_eq!(blade.render_db(&row, &data)?, "same template");
    clock.advance(50);
    assert_eq!(blade.render_db(&row, &data)?, "same template");
    assert_eq!(blade.compiles(), 1);
    blade.render_str("a different template", &data)?;

    // The compile entry still dates from START. This row can recompile once even though
    // its source is unchanged and the last render was more recent than updated_at.
    let later_row = Row {
        updated_at: Some(START as i64 + 40),
        ..row
    };
    assert_eq!(blade.render_db(&later_row, &data)?, "same template");
    assert_eq!(blade.compiles(), 3);
    Ok(())
}

#[test]
fn the_compiled_root_follows_changes_in_the_anonymous_view_lookup() -> Result<(), Box<dyn Error>> {
    use oxblade::{extend::StructuralInstrumentation, loader::FilesystemLoader, region::Registration};

    let root = tempfile::tempdir()?;
    let first = root.path().join("first");
    let second = root.path().join("second");
    std::fs::create_dir(&first)?;
    std::fs::create_dir(&second)?;
    std::fs::write(second.join("panel.blade.html"), "second")?;
    let loader = FilesystemLoader::new(root.path())
        .anonymous_path(&first)
        .anonymous_path(&second);
    // Re-enter the loader rather than taking oxblade's separate unchanged-root shortcut.
    let blade = StringBlade::builder(loader)
        .extend(|builder| {
            builder
                .prepare_source(str::to_owned)
                .structural_instrumentation(
                    StructuralInstrumentation::new(Registration::new("test.anonymous", "1"))
                        .markers("<!-- start -->", "<!-- end -->"),
                )
                .unwrap()
        })?
        .build()?;
    let template = StringTemplate::new("<x-panel />").with_cache_key("panel");
    assert_eq!(blade.render(&template, &json!({}))?, "second");
    assert_eq!(blade.render(&template, &json!({}))?, "second");
    assert_eq!(blade.compiles(), 1);
    std::fs::write(first.join("panel.blade.html"), "first")?;
    assert_eq!(blade.render(&template, &json!({}))?, "first");
    assert_eq!(blade.compiles(), 2);
    Ok(())
}
