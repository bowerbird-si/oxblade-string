//! Invariants: a template and data of any shape render without a panic; a render that
//! succeeds returns no more bytes than the output limit; a render that fails returns one of
//! the crate's errors; a template that spells none of the markup sinks never prints a data
//! value as markup.

#![no_main]

use libfuzzer_sys::fuzz_target;
use oxblade::loader::MemoryLoader;
use oxblade_string::{StringBlade, StringTemplate};
use oxblade_string_fuzz::{leaked, spells_a_sink, split, with_canary};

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

    match blade.render(&template, &plain) {
        Ok(html) => {
            assert!(html.len() <= output_limit, "{} bytes", html.len());
            assert!(
                spells_a_sink(source) || !leaked(source, &html),
                "a data value reached the output as markup"
            );
        }
        Err(error) => {
            let _ = error.to_string();
        }
    }

    // With a markup entry a raw echo has trusted markup to print.
    match blade.render_with_markup(&template, &data, &[("m", "<b>m</b>")]) {
        Ok(html) => assert!(html.len() <= output_limit, "{} bytes", html.len()),
        Err(error) => {
            let _ = error.to_string();
        }
    }
});
