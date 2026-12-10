//! Invariants: any table, field, id and template give a key of 32 lower-case hex
//! characters that follows PHP's recipe, or the key that was given; the same input always
//! gives the same key; nothing panics.

#![no_main]

use libfuzzer_sys::fuzz_target;
use md5::Digest as _;
use oxblade_string::{StringTemplate, db_cache_key};

/// PHP's `getCompiledPath`: `md5(strtolower(str_replace(['-', '.'], '_', $path)))`, where
/// `strtolower` lower-cases ASCII letters only.
fn php_recipe(table: &str, field: &str, id: &str) -> String {
    use std::fmt::Write as _;
    let path: String = format!("db_{table}_{field}_{id}")
        .chars()
        .map(|character| match character {
            'A'..='Z' => character.to_ascii_lowercase(),
            '-' | '.' => '_',
            other => other,
        })
        .collect();
    let digest = md5::Md5::digest(path.as_bytes());
    digest.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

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
    assert_eq!(key, php_recipe(table, field, id), "{table:?} {field:?} {id:?}");
    assert_eq!(key, db_cache_key(table, field, id));

    let template = StringTemplate::new(source);
    assert!(is_hex(&template.name()), "{}", template.name());
    assert!(is_hex(&template.effective_cache_key()));
    assert_eq!(template.name(), StringTemplate::new(source).name());
    let given = StringTemplate::new(source).with_cache_key(id);
    assert_eq!(given.effective_cache_key(), id);
});
