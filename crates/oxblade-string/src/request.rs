//! Bounded measurement of borrowed request facts before oxblade copies or evaluates them.

use oxblade::{
    engine::RequestContext,
    value::{Value, ValueMap},
};
use serde_json::Value as Json;

use crate::{Error, ErrorKind, LimitKind, limits::MAX_DATA_DEPTH};

pub(crate) fn check(request: &RequestContext<'_>, limit: usize) -> Result<(), Error> {
    let mut budget = Bytes(limit);
    budget.charge(request.environment.len())?;
    if let Some(locale) = &request.locale {
        budget.charge(locale.len())?;
    }
    for fields in [
        &request.session,
        &request.old_input,
        &request.context,
        &request.errors,
    ] {
        budget.fields(fields, 0)?;
    }
    budget.charge(request.abilities.len())?;
    budget.charge_slack(
        request.abilities.capacity(),
        request.abilities.len(),
        std::mem::size_of::<(String, bool)>(),
    )?;
    for name in request.abilities.keys() {
        budget.charge(name.len())?;
    }
    if let Some(user) = &request.user {
        budget.value(user, 0)?;
    }
    Ok(())
}

struct Bytes(usize);

fn exceeded() -> Error {
    Error::new(ErrorKind::Limit(LimitKind::RequestBytes))
}

impl Bytes {
    fn charge(&mut self, amount: usize) -> Result<(), Error> {
        self.0 = self.0.checked_sub(amount).ok_or_else(exceeded)?;
        Ok(())
    }

    fn charge_slack(&mut self, capacity: usize, len: usize, entry_bytes: usize) -> Result<(), Error> {
        // Bound excess backing capacity that oxblade clones alongside live entries,
        // without penalizing normal small or 2x-grown containers.
        let allowed = len.saturating_mul(2).max(8);
        let slack = capacity.saturating_sub(allowed);
        if slack > 0 {
            self.charge(slack.saturating_mul(entry_bytes))?;
        }
        Ok(())
    }

    fn charge_value(&mut self, depth: usize) -> Result<(), Error> {
        if depth > MAX_DATA_DEPTH {
            return Err(exceeded());
        }
        self.charge(1)
    }

    fn fields(&mut self, fields: &ValueMap<'_>, depth: usize) -> Result<(), Error> {
        // Every entry costs at least a value tag. Refuse wide or sparsely over-allocated
        // containers before walking or handing them to oxblade to clone.
        if fields.len() > self.0 {
            return Err(exceeded());
        }
        self.charge_slack(
            fields.capacity(),
            fields.len(),
            std::mem::size_of::<(String, Value<'_>)>(),
        )?;
        for (key, value) in fields {
            self.charge(key.len())?;
            self.value(value, depth)?;
        }
        Ok(())
    }

    fn value(&mut self, value: &Value<'_>, depth: usize) -> Result<(), Error> {
        // JSON shares the native value tag and depth budget.
        if !matches!(value, Value::Json(_)) {
            self.charge_value(depth)?;
        }
        match value {
            Value::Null | Value::Bool(_) => Ok(()),
            Value::Int(_) | Value::Float(_) => self.charge(8),
            Value::Str(text) | Value::Html(text) => self.charge(text.len()),
            Value::Map(fields) => self.fields(fields, depth + 1),
            Value::List(items) => {
                if items.len() > self.0 {
                    return Err(exceeded());
                }
                self.charge_slack(items.capacity(), items.len(), std::mem::size_of::<Value<'_>>())?;
                for item in items {
                    self.value(item, depth + 1)?;
                }
                Ok(())
            }
            Value::Object(_) => Err(Error::new(ErrorKind::InvalidData(
                "request facts must use plain values or JSON".to_owned(),
            ))),
            Value::Json(value) => self.json(value, depth),
        }
    }

    fn json(&mut self, value: &Json, depth: usize) -> Result<(), Error> {
        self.charge_value(depth)?;
        match value {
            Json::Null | Json::Bool(_) => Ok(()),
            // Also measures text-backed numbers when serde_json's arbitrary_precision is enabled.
            Json::Number(number) => serde_json::to_writer(self, number).map_err(|_| exceeded()),
            Json::String(text) => self.charge(text.len()),
            Json::Array(items) => {
                if items.len() > self.0 {
                    return Err(exceeded());
                }
                for item in items {
                    self.json(item, depth + 1)?;
                }
                Ok(())
            }
            Json::Object(fields) => {
                if fields.len() > self.0 {
                    return Err(exceeded());
                }
                for (key, value) in fields {
                    self.charge(key.len())?;
                    self.json(value, depth + 1)?;
                }
                Ok(())
            }
        }
    }
}

impl std::io::Write for Bytes {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or_else(|| std::io::Error::other("request payload exceeds the byte limit"))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn byte_accounting_covers_all_facts_and_nested_values() {
        let json = json!({"é": ["abc", 100]});
        let request = RequestContext::new()
            .with_environment("dev")
            .with_locale("fr")
            .with_session(ValueMap::from([("s".into(), Value::html("é"))]))
            .with_old_input(ValueMap::from([("old".into(), Value::Null)]))
            .with_context(ValueMap::from([("ctx".into(), Value::Int(7))]))
            .with_errors(ValueMap::from([(
                "err".into(),
                Value::List(vec![Value::Bool(true)]),
            )]))
            .with_user(Value::Json(&json))
            .with_abilities([("edit".into(), true)].into_iter().collect());
        let bytes = 5 + 4 + 4 + 12 + 5 + 12 + 5;
        assert!(check(&request, bytes + 1).is_ok());
        assert!(check(&request, bytes).is_ok());
        assert_eq!(
            check(&request, bytes - 1).unwrap_err().kind,
            ErrorKind::Limit(LimitKind::RequestBytes)
        );
    }

    #[test]
    fn depth_is_bounded_across_native_and_json_containers() {
        let mut json = Json::Null;
        for _ in 0..MAX_DATA_DEPTH {
            json = Json::Array(vec![json]);
        }
        let request = RequestContext::new().with_user(Value::Json(&json));
        assert!(check(&request, 1024).is_ok());
        let request = request.with_user(Value::List(vec![Value::Json(&json)]));
        assert_eq!(
            check(&request, 1024).unwrap_err().kind,
            ErrorKind::Limit(LimitKind::RequestBytes)
        );
    }
}
