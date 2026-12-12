//! Invariants: any table, field, id and template give a key of 32 lower-case hex
//! characters for arbitrary inputs and match fixed PHP cases; the same input always
//! gives the same key; nothing panics.

#![no_main]

use libfuzzer_sys::fuzz_target;
use oxblade_string::{StringTemplate, db_cache_key};

/// Fixed values from the pinned PHP fixtures.
const DB_KEYS: [(&str, &str, &str, &str); 3] = [
    ("templates", "content", "7", "0a8253d4700790865205ec0136d4fdf9"),
    ("TÉ-1.2", "content", "4", "c302f0ffbc815ef7882531b79c73f9f2"),
    ("templates", "content", "4_5", "277cc15d1df4454405787812907a1dac"),
];

fn is_hex(key: &str) -> bool {
    key.len() == 32
        && key
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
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
    for (table, field, id, php) in DB_KEYS {
        assert_eq!(db_cache_key(table, field, id), php);
    }
    assert_eq!(
        StringTemplate::new("Hi {{ $name }}").name(),
        "f92365e75fd8163c8bcd82ee0914e251"
    );
    assert_eq!(key, db_cache_key(table, field, id));

    let template = StringTemplate::new(source);
    assert!(is_hex(&template.name()), "{}", template.name());
    assert!(is_hex(&template.effective_cache_key()));
    assert_eq!(template.name(), StringTemplate::new(source).name());
    let given = StringTemplate::new(source).with_cache_key(id);
    assert_eq!(given.effective_cache_key(), id);
});
