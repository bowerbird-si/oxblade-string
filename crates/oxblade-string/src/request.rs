//! Bounded measurement and compaction of borrowed request facts before oxblade clones them.

use oxblade::{
    engine::RequestContext,
    value::{Value, ValueMap},
};
use serde_json::Value as Json;

use crate::{Error, ErrorKind, LimitKind, limits::MAX_DATA_DEPTH};

/// Checks `request` against `limit` and compacts all native maps and lists to their live entries
/// so downstream cloning cannot copy sparse or tombstone-inflated hash tables.
pub(crate) fn prepare<'a>(request: &RequestContext<'a>, limit: usize) -> Result<RequestContext<'a>, Error> {
    let mut budget = Bytes(limit);
    budget.charge(request.environment.len())?;
    if let Some(locale) = &request.locale {
        budget.charge(locale.len())?;
    }
    let session = budget.fields(&request.session, 0)?;
    let old_input = budget.fields(&request.old_input, 0)?;
    let context = budget.fields(&request.context, 0)?;
    let errors = budget.fields(&request.errors, 0)?;
    budget.charge(request.abilities.len())?;
    for name in request.abilities.keys() {
        budget.charge(name.len())?;
    }
    let abilities = request
        .abilities
        .iter()
        .map(|(name, &allowed)| (name.clone(), allowed))
        .collect();
    budget.charge_slack(
        request.abilities.capacity(),
        request.abilities.len(),
        std::mem::size_of::<(String, bool)>(),
    )?;
    let user = match &request.user {
        Some(user) => Some(budget.value(user, 0)?),
        None => None,
    };

    // Copy host-only state (`budget`, `environment`, `locale`, and private `context_attachments`)
    // without cloning any caller map backing tables, then attach the freshly compacted fields.
    let mut compacted = request.clone_host_state();
    compacted.session = session;
    compacted.old_input = old_input;
    compacted.context = context;
    compacted.errors = errors;
    compacted.abilities = abilities;
    compacted.user = user;
    Ok(compacted)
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

    fn fields<'a>(&mut self, fields: &ValueMap<'a>, depth: usize) -> Result<ValueMap<'a>, Error> {
        // Every entry costs at least a value tag. Refuse wide or over-reserved containers before
        // walking or cloning request attachments.
        if fields.len() > self.0 {
            return Err(exceeded());
        }
        self.charge_slack(
            fields.capacity(),
            fields.len(),
            std::mem::size_of::<(String, Value<'_>)>(),
        )?;
        let mut compacted = ValueMap::with_capacity(fields.len());
        for (key, value) in fields {
            self.charge(key.len())?;
            let compact_value = self.value(value, depth)?;
            compacted.insert(key.clone(), compact_value);
        }
        Ok(compacted)
    }

    fn value<'a>(&mut self, value: &Value<'a>, depth: usize) -> Result<Value<'a>, Error> {
        // JSON shares the native value tag and depth budget.
        if !matches!(value, Value::Json(_)) {
            self.charge_value(depth)?;
        }
        match value {
            Value::Null => Ok(Value::Null),
            Value::Bool(flag) => Ok(Value::Bool(*flag)),
            Value::Int(number) => {
                self.charge(8)?;
                Ok(Value::Int(*number))
            }
            Value::Float(number) => {
                self.charge(8)?;
                Ok(Value::Float(*number))
            }
            Value::Str(text) => {
                self.charge(text.len())?;
                Ok(Value::Str(text.clone()))
            }
            Value::Html(text) => {
                self.charge(text.len())?;
                Ok(Value::Html(text.clone()))
            }
            Value::Map(fields) => Ok(Value::Map(self.fields(fields, depth + 1)?)),
            Value::List(items) => {
                if items.len() > self.0 {
                    return Err(exceeded());
                }
                self.charge_slack(items.capacity(), items.len(), std::mem::size_of::<Value<'_>>())?;
                let mut compacted = Vec::with_capacity(items.len());
                for item in items {
                    compacted.push(self.value(item, depth + 1)?);
                }
                Ok(Value::List(compacted))
            }
            Value::Object(_) => Err(Error::new(ErrorKind::InvalidData(
                "request facts must use plain values or JSON".to_owned(),
            ))),
            Value::Json(value) => {
                self.json(value, depth)?;
                Ok(Value::Json(value))
            }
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
        assert!(prepare(&request, bytes + 1).is_ok());
        assert!(prepare(&request, bytes).is_ok());
        assert_eq!(
            prepare(&request, bytes - 1).unwrap_err().kind,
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
        assert!(prepare(&request, 1024).is_ok());
        let request = request.with_user(Value::List(vec![Value::Json(&json)]));
        assert_eq!(
            prepare(&request, 1024).unwrap_err().kind,
            ErrorKind::Limit(LimitKind::RequestBytes)
        );
    }

    #[test]
    fn sparse_over_reserved_maps_are_rejected_and_deleted_maps_are_compacted() {
        let mut reserved = ValueMap::with_capacity(4096);
        reserved.insert("k".into(), Value::Int(1));
        let reserved_request = RequestContext::new().with_session(reserved);
        assert_eq!(
            prepare(&reserved_request, 256).unwrap_err().kind,
            ErrorKind::Limit(LimitKind::RequestBytes)
        );

        let mut large_deleted = ValueMap::new();
        for i in 0..4096 {
            large_deleted.insert(format!("k{i}"), Value::Int(i));
        }
        for i in 1..4096 {
            large_deleted.swap_remove(&format!("k{i}"));
        }
        assert_eq!(large_deleted.len(), 1);
        let large_deleted_request = RequestContext::new().with_old_input(large_deleted);
        assert_eq!(
            prepare(&large_deleted_request, 256 * 1024).unwrap_err().kind,
            ErrorKind::Limit(LimitKind::RequestBytes)
        );

        let mut deleted = ValueMap::new();
        for i in 0..128 {
            deleted.insert(format!("k{i}"), Value::Int(i));
        }
        for i in 1..128 {
            deleted.swap_remove(&format!("k{i}"));
        }
        assert_eq!(deleted.len(), 1);

        let mut nested_deleted = ValueMap::new();
        for i in 0..64 {
            nested_deleted.insert(format!("n{i}"), Value::Int(i));
        }
        for i in 1..64 {
            nested_deleted.shift_remove(&format!("n{i}"));
        }
        let mut ctx = ValueMap::new();
        ctx.insert("nested".into(), Value::Map(nested_deleted));

        #[derive(Debug, PartialEq, Eq)]
        struct HostTag(&'static str);

        let request = RequestContext::new()
            .with_environment("staging")
            .with_locale("nl")
            .with_old_input(deleted)
            .with_context(ctx)
            .with_context_attachment(HostTag("tenant-42"));

        let compacted = prepare(&request, 256 * 1024).unwrap();
        assert_eq!(compacted.environment, "staging");
        assert_eq!(compacted.locale.as_deref(), Some("nl"));
        assert_eq!(
            compacted.context_attachment::<HostTag>(),
            Some(&HostTag("tenant-42"))
        );
        assert_eq!(compacted.old_input.len(), 1);
        assert!(compacted.old_input.capacity() <= 8);
        assert!(matches!(compacted.old_input.get("k0"), Some(Value::Int(0))));
        let Some(Value::Map(nested)) = compacted.context.get("nested") else {
            panic!("missing compacted nested map");
        };
        assert_eq!(nested.len(), 1);
        assert!(nested.capacity() <= 8);
        assert!(matches!(nested.get("n0"), Some(Value::Int(0))));
    }
}
