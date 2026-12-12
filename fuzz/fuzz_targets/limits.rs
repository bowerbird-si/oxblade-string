//! Invariants: for templates built by nesting, repetition, looping and long chains, with
//! data nested deeply or padded, the outcome is the one each case states. A template over
//! the size limit is `TemplateBytes`, oversized data is `DataBytes`, deep data is
//! `DataDepth`, a loop that cannot finish is an engine limit, and data that is not an object
//! is `InvalidData`. Nothing panics, and nothing runs past the budgets.

#![no_main]

use libfuzzer_sys::fuzz_target;
use oxblade::loader::MemoryLoader;
use oxblade_string::{Error, ErrorKind, LimitKind, Limits, StringBlade};
use serde_json::{Value, json};

/// The work budget of this target's engine.
const WORK: usize = 1 << 20;

/// What a case must give.
enum Expect {
    /// The render succeeds.
    Output,
    /// The render succeeds, or an engine limit stops it: the engine's accounting of the
    /// copies decides which.
    OutputOrLimit,
    /// A limit is exceeded: one of these.
    Limit(&'static [LimitKind]),
    /// The engine refuses to run or compile the template.
    Engine,
    /// The data is not a JSON object.
    InvalidData,
}

fn check(blade: &StringBlade<MemoryLoader>, source: &str, data: &Value, expected: Expect) {
    let result = blade.render_str(source, data);
    let shown = source.chars().take(48).collect::<String>();
    match (expected, result.as_ref()) {
        (Expect::Output, Ok(_)) => {}
        (
            Expect::OutputOrLimit,
            Ok(_)
            | Err(Error {
                kind: ErrorKind::Limit(_),
                ..
            }),
        ) => {}
        (Expect::Limit(kinds), Err(error)) => assert!(
            kinds.iter().any(|kind| error.kind == ErrorKind::Limit(*kind)),
            "{shown:?}: {error}"
        ),
        (Expect::Engine, Err(error)) => assert!(
            matches!(error.kind, ErrorKind::Render(_) | ErrorKind::Compile(_)),
            "{shown:?}: {error}"
        ),
        (Expect::InvalidData, Err(error)) => assert!(
            matches!(error.kind, ErrorKind::InvalidData(_)),
            "{shown:?}: {error}"
        ),
        (_, other) => panic!("{shown:?}: unexpected outcome {other:?}"),
    }
}

fuzz_target!(|bytes: &[u8]| {
    // At least 1, so a case does not lose its shape on a zero byte.
    let amount = |index: usize| usize::from(bytes.get(index).copied().unwrap_or(1)).max(1);
    // The size limits stay at their defaults. The time budgets are small, so a loop ends in
    // milliseconds and the target keeps up its rate: the `render` target covers the defaults.
    let Ok(blade) = StringBlade::builder(MemoryLoader::new())
        .limits(
            Limits::default()
                .with_work(WORK)
                .unwrap()
                .with_iterations(2000)
                .unwrap(),
        )
        .build()
    else {
        return;
    };
    let template_bytes = blade.limits().template_bytes();
    let data_bytes = blade.limits().data_bytes();
    let output_bytes = blade.limits().output_bytes();

    // Nested conditionals: at most 64 levels, each closer separated by a space, because an
    // `@` right after a word character is literal text.
    let depth = amount(0).min(64);
    check(
        &blade,
        &format!("{}x{}", "@if(a) ".repeat(depth), " @endif".repeat(depth)),
        &json!({ "a": true }),
        Expect::Output,
    );

    // Nested loops: the first outer iteration already runs more than the iteration limit.
    let inner = amount(2).min(50);
    check(
        &blade,
        &format!(
            "@for(i in 0..{}) {} @endfor",
            amount(1) * 1000,
            "@for(j in 0..1000) x @endfor ".repeat(inner)
        ),
        &json!({}),
        Expect::Limit(&[LimitKind::Render]),
    );

    // A field and index chain longer than the data is deep.
    check(
        &blade,
        &format!("{{{{ a {} }}}}", "[0]".repeat(amount(3) * 40)),
        &json!({ "a": [[[[[]]]]] }),
        Expect::Engine,
    );

    // A long literal: kept while the template is under the size limit.
    let literal = "l".repeat(amount(4) * 2048);
    check(
        &blade,
        &literal,
        &json!({}),
        if literal.len() > template_bytes {
            Expect::Limit(&[LimitKind::TemplateBytes])
        } else {
            Expect::Output
        },
    );

    // The same literal five times in one echo: the data limit, the output limit or the work
    // limit ends it. Work is charged for the copies, so a literal near the work budget may
    // end either way.
    let data_size = literal.len() + r#"{"s":""}"#.len();
    let copies = literal.len() * 32 + 1024;
    check(
        &blade,
        "{{ s + s + s + s + s }}",
        &json!({ "s": literal }),
        if data_size > data_bytes {
            Expect::Limit(&[LimitKind::DataBytes])
        } else if literal.len() * 5 > output_bytes {
            Expect::Limit(&[LimitKind::Render])
        } else if copies <= WORK {
            Expect::Output
        } else {
            Expect::OutputOrLimit
        },
    );

    // A loop that compares large values and writes nothing: the case the work limit bounds.
    check(
        &blade,
        "@for(i in 0..100000) @if(s == s) @endif @endfor",
        &json!({ "s": "q".repeat((amount(5) * 1024).min(200_000)) }),
        Expect::Limit(&[LimitKind::Render]),
    );

    // A template over the size limit, and one far over it.
    check(
        &blade,
        &"z".repeat(template_bytes + 1),
        &json!({}),
        Expect::Limit(&[LimitKind::TemplateBytes]),
    );
    check(
        &blade,
        &"z".repeat(2 * 1024 * 1024),
        &json!({}),
        Expect::Limit(&[LimitKind::TemplateBytes]),
    );

    // Data nested past the depth limit: narrow, so only the depth can refuse it.
    let mut deep = json!(0);
    for _ in 0..64 + amount(6).min(100) {
        deep = json!([deep]);
    }
    check(
        &blade,
        "ok",
        &json!({ "deep": deep }),
        Expect::Limit(&[LimitKind::DataDepth]),
    );

    // Data far over the size limit: shallow, so only the size can refuse it.
    check(
        &blade,
        "ok",
        &json!({ "pad": "p".repeat(400 * 1024) }),
        Expect::Limit(&[LimitKind::DataBytes]),
    );
    // Both: whichever the check meets first.
    check(
        &blade,
        "ok",
        &json!({ "deep": deep, "pad": "p".repeat(400 * 1024) }),
        Expect::Limit(&[LimitKind::DataDepth, LimitKind::DataBytes]),
    );

    // A wide, shallow array that fits: the crate's data-walk test also verifies the
    // auxiliary frame count independently of this width.
    check(
        &blade,
        "ok",
        &json!({ "wide": vec![Value::Null; amount(7) * 80] }),
        Expect::Output,
    );

    // Data that is not an object.
    check(&blade, "ok", &json!([1, 2, 3]), Expect::InvalidData);
});
