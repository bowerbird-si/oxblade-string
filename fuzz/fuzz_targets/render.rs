//! Invariants: a template and data of any shape render without a panic; a render that
//! succeeds returns no more bytes than the output limit; a render that fails returns one of
//! the crate's errors. The sink-free render must escape plain values. Known sinks are
//! exercised independently so they cannot mask a leak from a different construct.

#![no_main]

use libfuzzer_sys::fuzz_target;
use oxblade::loader::MemoryLoader;
use oxblade_string::{StringBlade, StringTemplate};
use oxblade_string_fuzz::{CANARY, leaked, split, with_canary};
use serde_json::json;

fn check_sink(blade: &StringBlade<MemoryLoader>, selector: u8) {
    let data = json!({ "c": CANARY });
    let cases = [
        ("{{ c }}", "&lt;b&gt;oxblade-string-canary&lt;/b&gt;"),
        ("{{{ c }}}", "&lt;b&gt;oxblade-string-canary&lt;/b&gt;"),
        ("@lang(c)", CANARY),
        ("@choice(c, 1)", CANARY),
        (
            "@json(c)",
            r#""\u003Cb\u003Eoxblade-string-canary\u003C\/b\u003E""#,
        ),
        ("@js(c)", r"'\u003Cb\u003Eoxblade-string-canary\u003C\/b\u003E'"),
        (
            "{{ json(c, ['unescaped_slashes']) }}",
            r#""<b>oxblade-string-canary</b>""#,
        ),
        (
            "{{ js(c, ['unescaped_slashes']) }}",
            r"'\u003Cb\u003Eoxblade-string-canary\u003C/b\u003E'",
        ),
    ];
    let slot = usize::from(selector) % (cases.len() + 1);
    if let Some((source, expected)) = cases.get(slot) {
        assert_eq!(
            blade.render_str(source, &data).as_deref().ok(),
            Some(*expected),
            "{source}"
        );
    } else {
        let template = StringTemplate::new("{!! c !!}");
        assert!(blade.render(&template, &data).is_err());
        assert_eq!(
            blade
                .render_with_markup(&template, &data, &[("c", CANARY)])
                .as_deref()
                .ok(),
            Some(CANARY)
        );
    }
}

fuzz_target!(|bytes: &[u8]| {
    let Some((source, data)) = split(bytes) else {
        return;
    };
    let plain = with_canary(&data);
    let Ok(blade) = StringBlade::builder(MemoryLoader::new()).build() else {
        return;
    };
    let output_limit = blade.limits().output_bytes();
    let template = StringTemplate::new(source).with_cache_key("fuzz");

    if let Ok(html) = blade.render(&template, &plain) {
        assert!(html.len() <= output_limit, "{} bytes", html.len());
    }

    let mut sink_free = source.to_owned();
    for sink in ["{!!", "@lang", "@choice", "@json", "@js", "json", "js"] {
        sink_free = sink_free.replace(sink, " ");
    }
    if let Ok(html) = blade.render_str(&sink_free, &plain) {
        assert!(
            !leaked(&sink_free, &html),
            "a data value reached the output as markup"
        );
    }
    check_sink(&blade, bytes.first().copied().unwrap_or_default());

    // With a markup entry a raw echo has trusted markup to print.
    match blade.render_with_markup(&template, &data, &[("m", "<b>m</b>")]) {
        Ok(html) => assert!(html.len() <= output_limit, "{} bytes", html.len()),
        Err(error) => {
            let _ = error.to_string();
        }
    }
});
