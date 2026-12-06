//! Invariants: a template and data of any shape render without a panic; a render that
//! succeeds returns no more bytes than the output limit; a render that fails returns one of
//! the crate's errors.

#![no_main]

use libfuzzer_sys::fuzz_target;
use oxblade::loader::MemoryLoader;
use oxblade_string::{StringBlade, StringTemplate};
use serde_json::json;

fuzz_target!(|bytes: &[u8]| {
    let Ok(input) = std::str::from_utf8(bytes) else {
        return;
    };
    let (source, raw_data) = input.split_once('\n').unwrap_or((input, ""));
    let data: serde_json::Value = serde_json::from_str(raw_data).unwrap_or_else(|_| json!({}));
    let Ok(blade) = StringBlade::builder(MemoryLoader::new()).build() else {
        return;
    };
    let output_limit = blade.limits().output_bytes();
    let template = StringTemplate::new(source).with_cache_key("fuzz");
    for result in [
        blade.render(&template, &data),
        // With a markup entry a raw echo has trusted markup to print.
        blade.render_with_markup(&template, &data, &[("m", "<b>m</b>")]),
    ] {
        match result {
            Ok(html) => assert!(html.len() <= output_limit, "{} bytes", html.len()),
            Err(error) => {
                let _ = error.to_string();
            }
        }
    }
});
