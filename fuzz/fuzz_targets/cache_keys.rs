//! Invariants: any table, field, id and template give a key of 32 lower-case hex characters,
//! or the key that was given; the same input always gives the same key; nothing panics.

#![no_main]

use libfuzzer_sys::fuzz_target;
use oxblade_string::{StringTemplate, db_cache_key};

fn is_hex(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fuzz_target!(|bytes: &[u8]| {
    let Ok(input) = std::str::from_utf8(bytes) else {
        return;
    };
    let mut parts = input.split('\n');
    let (table, field, id, source) = (parts.next(), parts.next(), parts.next(), parts.next());
    let (Some(table), Some(field), Some(id), Some(source)) = (table, field, id, source) else {
        return;
    };
    let key = db_cache_key(table, field, id);
    assert!(is_hex(&key), "{key}");
    assert_eq!(key, db_cache_key(table, field, id));

    let template = StringTemplate::new(source);
    assert!(is_hex(&template.name()), "{}", template.name());
    assert!(is_hex(&template.effective_cache_key()));
    assert_eq!(template.name(), StringTemplate::new(source).name());
    let given = StringTemplate::new(source).with_cache_key(id);
    assert_eq!(given.effective_cache_key(), id);
});
