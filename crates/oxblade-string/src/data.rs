//! View data: a JSON object, plus markup the application declares trusted.

use oxblade::value::{Value, ValueMap};
use serde_json::Value as Json;

use crate::{
    error::{Error, ErrorKind, LimitKind},
    limits::{Limits, MAX_DATA_DEPTH},
};

/// One field of view data that holds markup the application trusts.
///
/// `(&str, &str)` pairs: `(name, html)`.
pub type Markup<'a> = &'a [(&'a str, &'a str)];

/// Checks the data against the limits and prepares it for the engine.
///
/// The data must be a JSON object. Its depth and its size are checked before anything reads
/// it recursively, so a value built in memory is refused however deep it is. The size is
/// the length of its JSON form, keys included, plus, for each markup entry, its name, its
/// text and one byte. It is measured without copying the data: a walk keeps a lower bound and
/// stops at the limit, then a writer stops at the first byte over it. A markup entry replaces a
/// field of the data or adds it, as a trusted value an escaped echo still escapes and a
/// raw echo prints as it is.
pub(crate) fn prepare<'a>(
    data: &'a Json,
    markup: Markup<'a>,
    limits: &Limits,
) -> Result<ValueMap<'a>, Error> {
    let Some(fields) = data.as_object() else {
        return Err(Error::new(ErrorKind::InvalidData(
            "view data must be a JSON object".to_owned(),
        )));
    };
    measure(data, markup, limits)?;
    let mut map: ValueMap<'a> = fields
        .iter()
        .map(|(name, value)| (name.clone(), Value::Json(value)))
        .collect();
    for (name, html) in markup {
        map.insert((*name).to_owned(), Value::html((*html).to_owned()));
    }
    Ok(map)
}

/// The largest whole number the engine prints as it is.
const LARGEST_INTEGER: i64 = i64::MAX;

/// Whether a JSON number prints as it is.
///
/// `is_i64` covers every integer up to `i64::MAX`, and `is_f64` a float. The rest are
/// integers above the signed 64-bit range, which oxblade prints through a float, and
/// integers beyond what a `u64` holds, which only a caller's `arbitrary_precision` feature
/// lets `serde_json` hold.
fn prints_exactly(is_i64: bool, is_f64: bool) -> bool {
    is_i64 || is_f64
}

/// Refuses a number the engine would not print as it is.
fn check_number(number: &serde_json::Number) -> Result<(), Error> {
    if prints_exactly(number.is_i64(), number.is_f64()) {
        return Ok(());
    }
    Err(Error::new(ErrorKind::InvalidData(format!(
        "an integer in the data is above {LARGEST_INTEGER}, the largest the engine prints as it is"
    ))))
}

/// Refuses, anywhere in the data, a number the engine would not print as it is. The walk
/// keeps one frame per open container, so its own memory follows the depth of the data and
/// not its width, and it does not recurse.
pub(crate) fn check_numbers(data: &Json) -> Result<(), Error> {
    type Values<'a> = Box<dyn Iterator<Item = &'a Json> + 'a>;
    let mut frames: Vec<Values<'_>> = vec![Box::new(std::iter::once(data))];
    while let Some(frame) = frames.last_mut() {
        match frame.next() {
            None => {
                frames.pop();
            }
            Some(Json::Number(number)) => check_number(number)?,
            Some(Json::Array(items)) => frames.push(Box::new(items.iter())),
            Some(Json::Object(fields)) => frames.push(Box::new(fields.values())),
            Some(_) => {}
        }
    }
    Ok(())
}

/// Refuses data that nests too deep, is too large, or holds a number the engine prints
/// wrongly.
///
/// The first pass walks the value without recursion. It stops at the first value past the
/// depth limit, and as soon as a lower bound of the JSON size passes the byte limit: every
/// value takes at least one byte, every entry of a container one more, and a string its
/// own length. A container's entries are counted before a key is read or a child is
/// queued, so a wide value is refused without holding its width, and what the walk queues
/// never exceeds what the limit admits. The second pass measures the exact size, with a
/// writer that stops at the limit; the depth is bounded by then, so its recursion is too.
fn measure(data: &Json, markup: Markup<'_>, limits: &Limits) -> Result<(), Error> {
    let limit = limits.data_bytes() as u128;
    // A markup entry takes its name, its text and its entry in the map.
    let mut lower = 0u128;
    for (name, html) in markup {
        lower = lower.saturating_add(name.len() as u128 + html.len() as u128 + 1);
        if lower > limit {
            return Err(limits.exceeded(LimitKind::DataBytes));
        }
    }
    let markup_bytes = lower;
    let mut stack = vec![(data, 0usize)];
    while let Some((value, depth)) = stack.pop() {
        if depth > MAX_DATA_DEPTH {
            return Err(limits.exceeded(LimitKind::DataDepth));
        }
        lower = lower.saturating_add(1);
        if lower > limit {
            return Err(limits.exceeded(LimitKind::DataBytes));
        }
        match value {
            Json::Number(number) => check_number(number)?,
            Json::String(text) => {
                lower = lower.saturating_add(text.len() as u128);
                if lower > limit {
                    return Err(limits.exceeded(LimitKind::DataBytes));
                }
            }
            Json::Array(items) => {
                lower = lower.saturating_add(items.len() as u128);
                if lower > limit {
                    return Err(limits.exceeded(LimitKind::DataBytes));
                }
                stack.extend(items.iter().map(|item| (item, depth + 1)));
            }
            Json::Object(fields) => {
                lower = lower.saturating_add(fields.len() as u128);
                if lower > limit {
                    return Err(limits.exceeded(LimitKind::DataBytes));
                }
                for name in fields.keys() {
                    lower = lower.saturating_add(name.len() as u128);
                    if lower > limit {
                        return Err(limits.exceeded(LimitKind::DataBytes));
                    }
                }
                stack.extend(fields.values().map(|item| (item, depth + 1)));
            }
            _ => {}
        }
    }
    let budget = limit - markup_bytes;
    let mut writer = Limited { budget, json: false };
    let overflow = serde_json::to_writer(&mut writer, data).is_err() || writer.json;
    if overflow {
        return Err(limits.exceeded(LimitKind::DataBytes));
    }
    Ok(())
}

/// A writer that accepts at most `budget` bytes and reports JSON errors.
struct Limited {
    budget: u128,
    json: bool,
}

impl std::io::Write for Limited {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let len = buf.len() as u128;
        if len > self.budget {
            self.budget = 0;
            return Err(std::io::Error::other("view data exceeds the data size limit"));
        }
        self.budget -= len;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_must_be_an_object() {
        let error = prepare(&serde_json::json!([1, 2]), &[], &Limits::default()).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::InvalidData(_)));
    }

    #[test]
    fn size_and_depth_are_bounded_without_copying() {
        let limits = Limits::default().with_data_bytes(20).unwrap();
        let error = prepare(&serde_json::json!({ "a": "012345678901234567890" }), &[], &limits).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Limit(LimitKind::DataBytes));
        let error = prepare(
            &serde_json::json!({ "a": "0123456" }),
            &[("b", "<b>01234567890</b>")],
            &limits,
        )
        .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Limit(LimitKind::DataBytes));

        let mut deep = serde_json::json!(0);
        for _ in 0..70 {
            deep = serde_json::json!([deep]);
        }
        let error = prepare(&serde_json::json!({ "d": deep }), &[], &Limits::default()).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Limit(LimitKind::DataDepth));
        // Data just under the limit passes: the exact size decides, not the lower bound.
        let data = serde_json::json!({ "a": "0123456789" });
        assert!(
            prepare(
                &data,
                &[],
                &Limits::default().with_data_bytes(data.to_string().len()).unwrap()
            )
            .is_ok()
        );
    }

    /// The exact size includes the keys and the markup names.
    #[test]
    fn keys_and_markup_names_count() {
        let data = serde_json::json!({ "a": 1 });
        let exact = data.to_string().len();
        let limits = Limits::default().with_data_bytes(exact).unwrap();
        assert!(prepare(&data, &[], &limits).is_ok());
        // A markup entry of the same size adds its name and its value.
        let error = prepare(&data, &[("b", "1")], &limits).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Limit(LimitKind::DataBytes));
        // A long key counts even when the lower bound would pass.
        let data = serde_json::json!({ "k".repeat(40): 1 });
        let error = prepare(&data, &[], &Limits::default().with_data_bytes(30).unwrap()).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Limit(LimitKind::DataBytes));
    }

    /// A value built in memory can nest further than any parser allows. It is refused
    /// before anything walks it recursively, in a thread whose stack is too small for that.
    #[test]
    fn deep_data_is_refused_before_anything_reads_it_recursively() {
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| {
                // Built without `json!`: that serializes the value it is given, recursively.
                let mut deep = Json::Null;
                for _ in 0..1_000_000 {
                    deep = Json::Array(vec![deep]);
                }
                let data = Json::Object([("d".to_owned(), deep)].into_iter().collect());
                let error = prepare(&data, &[], &Limits::default()).unwrap_err();
                assert_eq!(error.kind, ErrorKind::Limit(LimitKind::DataDepth));
                // Dropping the value recurses too: leak it instead, it is a test's.
                std::mem::forget(data);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn wide_data_is_refused_early() {
        let wide = vec![Json::Null; 1_000_000];
        let data = serde_json::json!({ "w": wide });
        let error = prepare(&data, &[], &Limits::default()).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Limit(LimitKind::DataBytes));
        // Markup is counted one entry at a time: the first excess stops the walk.
        let error = prepare(
            &serde_json::json!({}),
            &[("a", "x"), ("b", &"y".repeat(300_000))],
            &Limits::default(),
        )
        .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Limit(LimitKind::DataBytes));
    }

    /// oxblade prints an integer above the signed 64-bit range through a float, which
    /// changes its last digits: 18446744073709551615 would print as 18446744073709552000.
    #[test]
    fn integers_above_the_signed_range_are_refused() {
        for number in [u64::MAX, 9_223_372_036_854_775_808] {
            let data = serde_json::json!({ "n": number });
            let error = prepare(&data, &[], &Limits::default()).unwrap_err();
            assert!(matches!(error.kind, ErrorKind::InvalidData(_)), "{number}");
            let error = check_numbers(&serde_json::json!({ "a": [[number]] })).unwrap_err();
            assert!(matches!(error.kind, ErrorKind::InvalidData(_)), "{number}");
        }
        let edges = serde_json::json!({ "max": i64::MAX, "min": i64::MIN, "f": 1.5 });
        assert!(prepare(&edges, &[], &Limits::default()).is_ok());
        assert!(check_numbers(&edges).is_ok());
    }

    /// The rule on its own, so that a case only a caller's feature can produce is covered:
    /// an integer that fits neither a `u64` nor an `i64` is not exact.
    #[test]
    fn a_number_is_exact_as_a_signed_integer_or_a_float() {
        assert!(prints_exactly(true, false));
        assert!(prints_exactly(false, true));
        assert!(!prints_exactly(false, false));
    }

    /// A caller may enable `serde_json`'s `arbitrary_precision` feature, which this crate's
    /// tests enable too. An integer beyond `u64::MAX` then stays an integer, and is refused
    /// like the others: the engine would print it through a float.
    #[test]
    fn integers_beyond_the_unsigned_range_are_refused() {
        let data: Json = serde_json::from_str(r#"{"n": 18446744073709551616}"#).unwrap();
        let number = data["n"].as_number().unwrap();
        assert!(number.as_u64().is_none() && number.as_i64().is_none());
        let error = check_numbers(&data).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::InvalidData(_)));
        let error = prepare(&data, &[], &Limits::default()).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::InvalidData(_)));
    }

    #[test]
    fn markup_replaces_a_field_and_the_rest_stays_json() {
        let data = serde_json::json!({ "title": "<T>", "n": 1 });
        let map = prepare(&data, &[("title", "<b>T</b>")], &Limits::default()).unwrap();
        let values: Vec<_> = map
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        assert_eq!(values.len(), 2);
        assert!(
            values
                .iter()
                .any(|(name, value)| name == "title" && value.is_trusted_html())
        );
        assert!(
            !values
                .iter()
                .any(|(name, value)| name == "n" && value.is_trusted_html())
        );
    }
}
