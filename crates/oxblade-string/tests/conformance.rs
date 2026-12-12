//! Compares the port with the fixtures PHP generated. Every case in `conformance/cases`
//! that has a Rust pair is rendered here and checked against `conformance/fixtures`, or
//! against the result the port documents where it differs from PHP on purpose.
//!
//! A failure names its case.

use std::{borrow::Cow, collections::BTreeMap, error::Error, sync::Arc, time::Duration};

use md5::{Digest as _, Md5};
use oxblade::{
    Helper,
    engine::RequestContext,
    loader::MemoryLoader,
    value::{Value, ValueMap},
};
use oxblade_string::{
    CacheOptions, DbOptions, DbTemplate, ErrorKind, StepClock, StringBlade, StringTemplate, db_cache_key,
};
use serde_json::{Value as Json, json};

struct Case {
    id: String,
    case: Json,
    fixture: Json,
}

fn load(group: &str) -> Result<Vec<Case>, Box<dyn Error>> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../conformance");
    let cases: Vec<Json> =
        serde_json::from_str(&std::fs::read_to_string(format!("{root}/cases/{group}.json"))?)?;
    let fixtures: Json =
        serde_json::from_str(&std::fs::read_to_string(format!("{root}/fixtures/{group}.json"))?)?;
    let fixtures = fixtures["cases"].as_object().ok_or("fixtures have no cases")?;
    cases
        .into_iter()
        .map(|case| {
            let id = case["id"].as_str().ok_or("a case has no id")?.to_owned();
            let fixture = fixtures
                .get(&id)
                .ok_or_else(|| format!("case {id} has no fixture"))?
                .clone();
            Ok(Case { id, case, fixture })
        })
        .collect()
}

fn text<'a>(value: &'a Json, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Json::as_str)
}

fn md5(text: &str) -> String {
    Md5::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// PHP's key for a template that gives none: `md5($template)`, or `md5('_empty_template_')`
/// for a template PHP's `empty()` holds.
fn derived_key(source: &str) -> String {
    if source.is_empty() || source == "0" {
        md5("_empty_template_")
    } else {
        md5(source)
    }
}

fn data(case: &Json) -> Json {
    case["data"]
        .as_object()
        .map_or_else(|| json!({}), |fields| Json::Object(fields.clone()))
}

/// The data over the setup layers, a later layer winning.
fn merged(case: &Json, layers: &[&str]) -> Json {
    let mut out = json!({});
    for layer in layers {
        if let Some(fields) = case["setup"][layer].as_object() {
            for (name, value) in fields {
                out[name] = value.clone();
            }
        }
    }
    if let Json::Object(fields) = data(case) {
        for (name, value) in fields {
            out[name] = value;
        }
    }
    out
}

/// The case's views for the port: `views`, with `rust_views` replacing the ones written in
/// PHP syntax.
fn views(case: &Json) -> Result<MemoryLoader, Box<dyn Error>> {
    let mut loader = MemoryLoader::new();
    for layer in ["views", "rust_views"] {
        if let Some(views) = case[layer].as_object() {
            for (name, source) in views {
                loader = loader.view(name, source.as_str().ok_or("a view is not a string")?);
            }
        }
    }
    Ok(loader)
}

fn show(result: Result<String, oxblade_string::Error>) -> Result<String, String> {
    result.map_err(|error| error.to_string())
}

fn render(
    blade: &StringBlade<MemoryLoader>,
    template: &StringTemplate,
    data: &Json,
) -> Result<String, String> {
    show(blade.render(template, data))
}

/// The request's facts of a case, as PHP's request would hold them.
fn request(facts: &Json) -> RequestContext<'_> {
    let session: ValueMap<'_> = facts["session_token"]
        .as_str()
        .map_or_else(ValueMap::new, |token| {
            [("_token".to_owned(), Value::string(token.to_owned()))]
                .into_iter()
                .collect()
        });
    let errors: ValueMap<'_> = facts["errors"].as_object().map_or_else(ValueMap::new, |_| {
        [("default".to_owned(), Value::Json(&facts["errors"]))]
            .into_iter()
            .collect()
    });
    let request = RequestContext::default()
        .with_session(session)
        .with_errors(errors);
    if facts["user"].is_null() {
        request
    } else {
        request.with_user(Value::Json(&facts["user"]))
    }
}

/// An engine with the registrations the case's PHP half got: a condition, a source hook, a
/// translation helper, or the helpers that read the request.
fn engine(case: &Json) -> Result<StringBlade<MemoryLoader>, Box<dyn Error>> {
    let setup = &case["setup"];
    let builder = StringBlade::builder(views(case)?);
    let builder = match text(case, "id").unwrap_or_default() {
        "string.composers" => builder.extend(|builder| {
            builder
                .creator(["<string>"], |_| json!({"created": "created"}))
                .composer(["<string>"], |_| json!({"word": "composed"}))
        })?,
        "string.compiler.extend" => builder.extend(|builder| {
            builder.prepare_source(|source| source.replace("ORACLE_ORIGINAL", "ORACLE_EXTENDED"))
        })?,
        "string.custom-conditions-string-only" | "string.custom-conditions-both" => {
            builder.condition("oracleOpen", |hour: i64| hour < 18)?
        }
        "blade.helpers-auth-can-env" | "blade.helpers-guest" => {
            let user = setup["user"].clone();
            let abilities: BTreeMap<String, bool> = setup["abilities"]
                .as_object()
                .map(|abilities| {
                    abilities
                        .iter()
                        .map(|(name, allowed)| (name.clone(), allowed.as_bool().unwrap_or(false)))
                        .collect()
                })
                .unwrap_or_default();
            let authenticate: Helper = Arc::new(move |_args| Ok(Value::Bool(!user.is_null())));
            let authorize: Helper = Arc::new(move |args| {
                let allowed = args
                    .first()
                    .and_then(|value| value.as_str())
                    .and_then(|name| abilities.get(name).copied())
                    .unwrap_or(false);
                Ok(Value::Bool(allowed))
            });
            builder.extend(move |builder| builder.authentication(authenticate).authorization(authorize))?
        }
        "blade.helpers-translation" => {
            let lines: BTreeMap<String, String> = setup["translations"]
                .as_object()
                .map(|lines| {
                    lines
                        .iter()
                        .map(|(key, line)| (key.clone(), line.as_str().unwrap_or_default().to_owned()))
                        .collect()
                })
                .unwrap_or_default();
            builder.helper(
                "__",
                Arc::new(move |args| {
                    let key = args
                        .first()
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_owned();
                    Ok(Value::string(
                        lines.get(&key).map_or(key.clone(), |line| line.clone()),
                    ))
                }),
            )?
        }
        _ => builder,
    };
    Ok(builder.build()?)
}

/// What the port must do with a case.
#[derive(Clone, Copy)]
enum Expect {
    /// Print what PHP printed, or fail where PHP failed.
    Php,
    /// Print this, where the port differs from PHP on purpose.
    Out(&'static str),
    /// Fail with a message that contains this, where the port differs from PHP on purpose.
    Err(&'static str),
}

/// The port's documented differences, by case. Everything else must match PHP.
fn expect(id: &str) -> Expect {
    match id {
        // An unbalanced echo is a compile error here; PHP prints it as text.
        "blade.errors-unbalanced-echo" => Expect::Err("unclosed echo"),
        // PHP serves the old template under a reused key until the TTL ends. The port never
        // serves content that is not the template's own.
        "string.options.ttl-fresh" => Expect::Out("B one"),
        // PHP's string compiler alone cannot check a condition: the check goes through the
        // application's compiler. The port's condition is registered on the engine itself.
        "string.custom-conditions-string-only" => Expect::Out("open "),
        // PHP loses the namespace hint or the engine, depending on when the factory resolves.
        "string.finder-namespaces-resolved-factory" | "string.finder-namespaces-recreated-factory" => {
            Expect::Out("Namespaced")
        }
        // PHP has a render callback; the port returns the string and leaves wrapping to the caller.
        "db.render-callback-wrap" => Expect::Out("body"),
        // PHP evaluates a database template without a view factory. The port resolves includes
        // and layouts like a string template.
        "db.includes-include" => Expect::Out("included"),
        "db.includes-extends" => Expect::Out("child\n"),
        // PHP renders an empty string for a field the model lacks. The port refuses: its
        // model trait has only string fields, so a field that is not a string is missing too.
        "db.missing-field" => Expect::Err("the model has no string field `content`"),
        _ => Expect::Php,
    }
}

fn check(result: Result<String, String>, id: &str, php: &Json, failures: &mut Vec<String>) {
    let php_out = text(php, "out");
    let php_error = php.get("error").is_some();
    let ok = match expect(id) {
        Expect::Php => match (&result, php_error) {
            (Ok(out), false) => Some(out.as_str()) == php_out,
            (Err(_), true) => true,
            _ => false,
        },
        Expect::Out(wanted) => result.as_deref() == Ok(wanted),
        Expect::Err(part) => result.as_deref().err().is_some_and(|error| error.contains(part)),
    };
    if !ok {
        failures.push(format!(
            "{id}: port {result:?}; php out {php_out:?}, php error {}",
            php.get("error")
                .map_or("none".to_owned(), |error| error.to_string())
        ));
    }
}

fn same(failures: &mut Vec<String>, id: &str, what: &str, ours: &str, php: &str) {
    if ours != php {
        failures.push(format!("{id}: {what} {ours:?}, php {php:?}"));
    }
}

#[test]
fn blade_group_matches_php() -> Result<(), Box<dyn Error>> {
    let mut failures = Vec::new();
    for Case { id, case, fixture } in load("blade")? {
        let Some(source) = text(&case, "rust") else {
            continue;
        };
        let blade = engine(&case)?;
        let template = StringTemplate::new(source);
        let facts = case["setup"]
            .as_object()
            .map_or_else(|| json!({}), |fields| Json::Object(fields.clone()));
        let result = match id.as_str() {
            // A raw echo prints a field the application declared markup; PHP prints any string.
            "blade.echo-raw" => blade.render_with_markup(
                &template,
                &data(&case),
                &[("label", data(&case)["label"].as_str().ok_or("label")?)],
            ),
            "blade.helpers-forms"
            | "blade.helpers-auth-can-env"
            | "blade.helpers-guest"
            | "blade.helpers-error" => blade.render_with_request(&template, &data(&case), &request(&facts)),
            _ => blade.render(&template, &data(&case)),
        };
        if let Some(expected) = text(&case, "rust_error_kind") {
            let actual = match result.as_ref().err().map(|error| &error.kind) {
                Some(ErrorKind::Compile(_)) => "compile",
                Some(ErrorKind::Load(_)) => "load",
                Some(ErrorKind::Render(_)) => "render",
                Some(_) => "another error",
                None => "success",
            };
            same(&mut failures, &id, "Rust error kind", actual, expected);
        } else if fixture.get("error").is_some() {
            failures.push(format!("{id}: missing expected Rust error kind"));
        }
        check(show(result), &id, &fixture, &mut failures);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn string_group_matches_php() -> Result<(), Box<dyn Error>> {
    let mut failures = Vec::new();
    for Case { id, case, fixture } in load("string")? {
        let Some(source) = text(&case, "rust") else {
            continue;
        };
        let setup = &case["setup"];
        let cache_key = text(setup, "cache_key");
        let result = if text(setup, "operation") == Some("reuse") {
            // PHP renders the first template under a key, ages the compiled file, then renders
            // the second under the same key.
            let clock = Arc::new(StepClock::at(1_700_000_000));
            let blade = StringBlade::builder(MemoryLoader::new())
                .clock(clock.clone())
                .build()?;
            let cache_key = cache_key.ok_or("reuse needs a cache key")?;
            let ttl = Duration::from_secs(
                setup["secondsTemplateCacheExpires"]
                    .as_u64()
                    .ok_or("reuse needs a TTL")?,
            );
            let template = StringTemplate::new(source)
                .with_cache_key(cache_key)
                .with_expires_after(ttl);
            let first = render(&blade, &template, &data(&case));
            same(
                &mut failures,
                &id,
                "first render",
                first.as_deref().unwrap_or_default(),
                text(&fixture, "first").unwrap_or_default(),
            );
            clock.advance(setup["age"].as_u64().unwrap_or(0));
            if setup["force"].as_bool() == Some(true) {
                blade.set_force_recompile(true);
            }
            let second = StringTemplate::new(text(setup, "second_rust").ok_or("second_rust")?)
                .with_cache_key(cache_key)
                .with_expires_after(ttl);
            render(&blade, &second, &data(&case))
        } else {
            let blade = engine(&case)?;
            let mut template = StringTemplate::new(source);
            if let Some(key) = cache_key {
                template = template.with_cache_key(key);
            }
            if let Some(seconds) = setup["secondsTemplateCacheExpires"].as_u64() {
                template = template.with_expires_after(Duration::from_secs(seconds));
            }
            if let Some(key) = text(setup, "templateRefKey") {
                template = template.with_ref_key(key);
            }
            let view_data = match id.as_str() {
                "string.data.merge" => merged(&case, &["merge_data"]),
                "string.data.shared" => merged(&case, &["shared", "merge_data"]),
                // PHP renders a view in the data, then escapes it. The caller renders it here.
                "string.data.renderables" => {
                    let data = data(&case);
                    let title = data["title"].as_str().ok_or("title")?;
                    json!({"fragment": format!("<b>{title}</b>")})
                }
                "string.view.with" => json!({"label": "array", "word": "fluent"}),
                _ => data(&case),
            };
            if let Some(key) = text(&fixture, "key") {
                // With no key given, each side derives it from its own template text: the
                // same key when the two texts are the same.
                let expected = match cache_key {
                    Some(_) => key.to_owned(),
                    None if source == text(&case, "php").unwrap_or_default() => key.to_owned(),
                    None => derived_key(source),
                };
                same(
                    &mut failures,
                    &id,
                    "key",
                    &template.effective_cache_key(),
                    &expected,
                );
            }
            if text(&fixture, "name").is_some_and(|name| name != "StringViewTemplate") {
                // PHP names the view after PHP's template; the port after its own pair.
                same(&mut failures, &id, "name", &template.name(), &md5(source));
            }
            if id == "string.view.get-view-template" {
                same(
                    &mut failures,
                    &id,
                    "template",
                    template.source(),
                    text(&fixture, "template").unwrap_or_default(),
                );
            }
            if id == "string.view.with-errors" {
                show(blade.render_with_request(&template, &view_data, &request(setup)))
            } else {
                render(&blade, &template, &view_data)
            }
        };
        check(result, &id, &fixture, &mut failures);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// A model as the cases describe one.
struct Model {
    table: String,
    id: Option<String>,
    updated_at: Option<i64>,
    fields: BTreeMap<String, String>,
}

impl DbTemplate for Model {
    fn field(&self, name: &str) -> Option<Cow<'_, str>> {
        self.fields.get(name).map(|value| Cow::Borrowed(value.as_str()))
    }

    fn table(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.table)
    }

    fn id(&self) -> Cow<'_, str> {
        self.id.as_deref().unwrap_or_default().into()
    }

    fn updated_at(&self) -> Option<i64> {
        self.updated_at
    }
}

fn model(case: &Json) -> Result<Model, Box<dyn Error>> {
    let model = &case["model"];
    let fields: BTreeMap<String, String> = model["fields"]
        .as_object()
        .ok_or("a model has no fields")?
        .iter()
        .map(|(name, value)| {
            Ok((
                name.clone(),
                value.as_str().ok_or("a field is not a string")?.to_owned(),
            ))
        })
        .collect::<Result<_, Box<dyn Error>>>()?;
    let id = match &model["id"] {
        Json::Null => None,
        Json::Array(values) => Some(
            values
                .iter()
                .map(|value| value.as_str().map_or_else(|| value.to_string(), str::to_owned))
                .collect::<Vec<_>>()
                .join("_"),
        ),
        value => Some(value.as_str().map_or_else(|| value.to_string(), str::to_owned)),
    };
    let updated_at = model["updated_at"].as_str().map(unix_seconds).transpose()?;
    Ok(Model {
        table: model["table"].as_str().ok_or("a model has no table")?.to_owned(),
        id,
        updated_at,
        fields,
    })
}

/// Seconds since the epoch of `YYYY-MM-DD HH:MM:SS`, read as UTC.
fn unix_seconds(text: &str) -> Result<i64, Box<dyn Error>> {
    let parts: Vec<i64> = text
        .split(['-', ' ', ':'])
        .map(str::parse)
        .collect::<Result<_, _>>()?;
    let (year, month, day) = (parts[0], parts[1], parts[2]);
    // Days since 1970-01-01, by the civil-from-days algorithm.
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Ok(days * 86_400 + parts[3] * 3600 + parts[4] * 60 + parts[5])
}

#[test]
fn db_group_matches_php() -> Result<(), Box<dyn Error>> {
    let mut failures = Vec::new();
    for Case { id, case, fixture } in load("db")? {
        let Some(source) = text(&case, "rust") else {
            continue;
        };
        let setup = &case["setup"];
        let options = &case["options"];
        let explicit_field = text(options, "field").or(text(options, "content_field"));
        let default_field = text(options, "model_default_field").unwrap_or("content");
        let field = explicit_field.unwrap_or(default_field);
        let mut model = model(&case)?;
        // The model holds the Rust pair of the field the case renders, when the model has it.
        if let Some(slot) = model.fields.get_mut(field) {
            *slot = source.to_owned();
        }
        let blade = StringBlade::builder(views(&case)?)
            .clock(Arc::new(StepClock::at(1_700_000_000)))
            .db_options(
                DbOptions::default()
                    .with_default_field(default_field)?
                    .with_cache(options["cache"].as_bool().unwrap_or(false)),
            )
            .build()?;
        if let Some(key) = text(&fixture, "key") {
            // Eloquent casts an auto-incrementing model's key to an integer: "A-2.0" is 0.
            // The port takes the id the model returns.
            let expected = match id.as_str() {
                "db.cache.key-punctuation" => "9bf8129a94dd8be558d34d860669d3f8",
                _ => key,
            };
            same(
                &mut failures,
                &id,
                "key",
                &db_cache_key(&model.table(), field, &model.id()),
                expected,
            );
        }
        let view_data = if setup["merge_data"].is_object() {
            merged(&case, &["merge_data"])
        } else if setup["with"].is_object() {
            // PHP calls `with([...])` after `make()`, so it overrides the data, then chains a
            // fluent `withWord('fluent')`.
            let mut view_data = data(&case);
            for (name, value) in setup["with"].as_object().ok_or("with")? {
                view_data[name] = value.clone();
            }
            view_data["word"] = json!("fluent");
            view_data
        } else {
            data(&case)
        };
        let render_db = |model: &Model| {
            show(match explicit_field {
                Some(field) => blade.render_db_field(model, field, &view_data),
                None => blade.render_db(model, &view_data),
            })
        };
        let result = match text(setup, "operation").unwrap_or_default() {
            "reuse" => {
                let first = render_db(&model);
                same(
                    &mut failures,
                    &id,
                    "first render",
                    first.as_deref().unwrap_or_default(),
                    text(&fixture, "first").unwrap_or_default(),
                );
                model.fields.insert(
                    field.to_owned(),
                    text(setup, "second_rust").ok_or("second_rust")?.to_owned(),
                );
                render_db(&model)
            }
            // PHP nests a view whose markup is printed unescaped. The caller renders it here
            // and declares it markup.
            "nest" => {
                let nested = case["views"]
                    .as_object()
                    .and_then(|views| views.values().next())
                    .and_then(Json::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let template = StringTemplate::new(source);
                show(blade.render_with_markup(&template, &json!({}), &[("fragment", nested.as_str())]))
            }
            _ => render_db(&model),
        };
        check(result, &id, &fixture, &mut failures);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn php_facts_that_are_settings_match_the_port() -> Result<(), Box<dyn Error>> {
    let cases = load("string")?;
    let fixture = |id: &str| {
        cases
            .iter()
            .find(|case| case.id == id)
            .map(|case| case.fixture.clone())
            .ok_or_else(|| -> Box<dyn Error> { format!("no case {id}").into() })
    };
    // PHP's default reuse time is 300 seconds.
    assert_eq!(
        fixture("string.config.cache-timeout-default")?["effective_ttl"],
        json!(300)
    );
    assert_eq!(
        CacheOptions::default().default_expires(),
        Duration::from_secs(300)
    );
    assert_eq!(
        fixture("string.config.cache-timeout-null")?["effective_ttl"],
        json!(0)
    );
    assert_eq!(fixture("string.view.null-template")?["template"], Json::Null);
    assert_eq!(
        fixture("string.view.null-template")?["name"],
        json!("StringViewTemplate")
    );
    assert_eq!(
        fixture("string.view.render-sections")?["out"],
        json!("{\"body\":\"Body \"}")
    );
    assert_eq!(
        fixture("string.compiler.text-reuse-time")?["error"]["class"],
        json!("TypeError")
    );
    // STRING_BLADE_CACHE_TIMEOUT holds the setting; the Laravel provider reads it.
    assert_eq!(
        fixture("string.config.cache-timeout-env")?["effective_ttl"],
        json!("45")
    );
    Ok(())
}

#[test]
fn every_case_has_a_fixture() -> Result<(), Box<dyn Error>> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../conformance");
    let mut ids = std::collections::BTreeSet::new();
    let mut fixtures = 0usize;
    for group in ["blade", "string", "db"] {
        let cases = load(group)?;
        assert!(!cases.is_empty());
        // `load` refuses a case without a fixture. A second case with the same id would be a
        // copy that proves nothing.
        for case in &cases {
            assert!(ids.insert(case.id.clone()), "{} is listed twice", case.id);
        }
        let committed: Json =
            serde_json::from_str(&std::fs::read_to_string(format!("{root}/fixtures/{group}.json"))?)?;
        fixtures += committed["cases"]
            .as_object()
            .ok_or("fixtures have no cases")?
            .len();
    }
    // One case per id across the three groups and one fixture per case: the count
    // parity.toml states.
    assert_eq!(ids.len(), 165);
    assert_eq!(fixtures, 165);
    Ok(())
}
