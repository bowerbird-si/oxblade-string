//! Invariants: a template built by nesting, repetition, looping or deep indexing, with data
//! nested to any depth, renders without a panic and within libFuzzer's timeout; a template
//! over the template size limit is always refused as `TemplateBytes`; oversized data is
//! always refused as `DataBytes`; anything else that fails fails with one of the crate's
//! errors.

#![no_main]

use libfuzzer_sys::fuzz_target;
use oxblade::loader::MemoryLoader;
use oxblade_string::{ErrorKind, LimitKind, StringBlade};
use serde_json::{Value, json};

fuzz_target!(|bytes: &[u8]| {
    let amount = |index: usize| bytes.get(index).copied().unwrap_or(1) as usize;
    // The size limits stay at their defaults. The time budgets are small, so a loop ends in
    // milliseconds and the target keeps up its rate; the `render` target covers the defaults.
    let Ok(blade) = StringBlade::builder(MemoryLoader::new())
        .limits(
            oxblade_string::Limits::default()
                .with_work(1 << 20)
                .unwrap()
                .with_iterations(2000)
                .unwrap(),
        )
        .build()
    else {
        return;
    };
    let mut checks: Vec<(String, Value)> = Vec::new();
    // Nested conditionals: up to 255 levels, each with its closer separated by a space,
    // because an @ right after a word character is literal text.
    let depth = amount(0);
    checks.push((
        format!("{}x{}", "@if(a) ".repeat(depth), " @endif".repeat(depth)),
        json!({ "a": true }),
    ));
    // Nested loops over ranges.
    checks.push((
        format!(
            "@for(i in 0..{}) {} @endfor",
            amount(1) * 1000,
            "@for(j in 0..1000) x @endfor ".repeat(amount(2).min(50))
        ),
        json!({}),
    ));
    // A long field and index chain.
    checks.push((format!("{{{{ a {} }}}}", "[0]".repeat(amount(3) * 40)), json!({ "a": [[[[[]]]]] })));
    // A long literal and a long concatenation.
    let literal = "l".repeat(amount(4) * 2048);
    checks.push((literal.clone(), json!({})));
    checks.push((format!("{{{{ s + s + s + s + s }}}}"), json!({ "s": literal })));
    // A loop that compares large values and writes nothing: the case the work limit bounds.
    checks.push((
        "@for(i in 0..100000) @if(s == s) @endif @endfor".to_owned(),
        json!({ "s": "q".repeat((amount(5) * 1024).min(200_000)) }),
    ));
    // A template over the size limit, and one far over it.
    checks.push(("z".repeat(blade.limits().template_bytes() + 1), json!({})));
    checks.push(("z".repeat(2 * 1024 * 1024), json!({})));
    // Data nested past the depth limit, and data far over the size limit.
    let mut deep = json!(0);
    for _ in 0..(blade.limits().depth() + amount(6).min(100)) {
        deep = json!([deep]);
    }
    checks.push(("ok".to_owned(), json!({ "deep": deep })));
    checks.push(("ok".to_owned(), json!({ "pad": "p".repeat(400 * 1024) })));
    checks.push(("ok".to_owned(), json!({ "deep": deep, "pad": "p".repeat(400 * 1024) })));
    // Data that is not an object.
    checks.push(("ok".to_owned(), json!([1, 2, 3])));

    for (source, data) in checks {
        let over = source.len() > blade.limits().template_bytes();
        let data_json = data.to_string();
        match blade.render_str(&source, &data) {
            Ok(_) => assert!(!over, "a template over the size limit rendered"),
            Err(error) => match &error.kind {
                ErrorKind::Limit(LimitKind::TemplateBytes) => assert!(over),
                ErrorKind::Limit(LimitKind::DataBytes) => {
                    assert!(data_json.len() > blade.limits().data_bytes())
                }
                _ => {}
            },
        }
    }
});
