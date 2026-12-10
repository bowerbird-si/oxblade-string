//! Invariants: under the restricted policy, a template of any shape with any data either
//! renders, with every value of the data HTML-escaped, or fails with one of the crate's
//! errors. Nothing panics, and the output stays far below a runaway size.

#![no_main]

use libfuzzer_sys::fuzz_target;
use oxblade_string::RestrictedBlade;
use oxblade_string_fuzz::{leaked, split, with_canary};

/// Far above what the policy's own ceilings let a template write.
const OUTPUT_CEILING: usize = 16 * 1024 * 1024;

fuzz_target!(|bytes: &[u8]| {
    let Some((source, data)) = split(bytes) else {
        return;
    };
    let plain = with_canary(&data);
    let blade = RestrictedBlade::new();
    match blade.render_str(source, &plain) {
        Ok(html) => {
            assert!(html.len() <= OUTPUT_CEILING, "{} bytes", html.len());
            assert!(
                !leaked(source, &html),
                "the restricted policy let a data value through as markup"
            );
        }
        Err(error) => {
            let _ = error.to_string();
        }
    }
    if let Err(error) = blade.check_str(source) {
        let _ = error.to_string();
    }
});
