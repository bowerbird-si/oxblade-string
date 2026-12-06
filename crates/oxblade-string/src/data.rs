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
/// The data must be a JSON object. Its size is measured without copying it: the writer stops
/// at the first byte over the limit. A markup entry replaces a field of the data or adds it,
/// as a trusted value an escaped echo still escapes and a raw echo prints as it is.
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

fn measure(data: &Json, markup: Markup<'_>, limits: &Limits) -> Result<(), Error> {
    let mut budget = limits.data_bytes() as u128;
    for (_, html) in markup {
        budget = budget.saturating_sub(html.len() as u128);
        if budget == 0 && !html.is_empty() {
            return Err(limits.exceeded(LimitKind::DataBytes));
        }
    }
    let mut writer = Limited { budget, json: false };
    let overflow = serde_json::to_writer(&mut writer, data).is_err() || writer.json;
    if overflow {
        return Err(limits.exceeded(LimitKind::DataBytes));
    }
    let mut stack = vec![(data, 0usize)];
    while let Some((value, depth)) = stack.pop() {
        if depth > MAX_DATA_DEPTH {
            return Err(limits.exceeded(LimitKind::DataDepth));
        }
        match value {
            Json::Array(items) => stack.extend(items.iter().map(|item| (item, depth + 1))),
            Json::Object(fields) => stack.extend(fields.values().map(|item| (item, depth + 1))),
            _ => {}
        }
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
