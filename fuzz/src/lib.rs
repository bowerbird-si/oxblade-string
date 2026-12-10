//! What the fuzz targets share: how an input splits into a template and data, and a value
//! that no template is given as markup.

use serde_json::{Value, json};

/// A value the data holds that no template is given as markup.
pub const CANARY: &str = "<b>oxblade-string-canary</b>";

/// The spellings through which a trusted template prints a data value as markup: the raw
/// echo, the translation directives, and the JSON and JavaScript encoders.
const SINKS: [&str; 5] = ["{!!", "@lang", "@choice", "@json", "@js"];

/// The input: a template, a newline, and the data as JSON. Data that is not JSON is `{}`.
pub fn split(bytes: &[u8]) -> Option<(&str, Value)> {
    let input = std::str::from_utf8(bytes).ok()?;
    let (source, raw_data) = input.split_once('\n').unwrap_or((input, ""));
    let data = serde_json::from_str(raw_data).unwrap_or_else(|_| json!({}));
    Some((source, data))
}

/// The data with the canary in it, when it is an object.
pub fn with_canary(data: &Value) -> Value {
    match data {
        Value::Object(fields) => {
            let mut fields = fields.clone();
            fields.insert("c".to_owned(), json!(CANARY));
            Value::Object(fields)
        }
        other => other.clone(),
    }
}

/// Whether the canary reached the output, for a template that does not contain it itself.
pub fn leaked(source: &str, html: &str) -> bool {
    !source.contains(CANARY) && html.contains(CANARY)
}

/// Whether the template spells a sink that prints a data value as markup.
pub fn spells_a_sink(source: &str) -> bool {
    SINKS.iter().any(|sink| source.contains(sink))
}
