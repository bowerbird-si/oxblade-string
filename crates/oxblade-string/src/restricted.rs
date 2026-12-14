//! Templates from authors you do not trust, under oxblade's restricted policy.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
};

use oxblade::engine::{EnvironmentBuilder, RestrictedEnvironment, RestrictedPolicy};
use serde_json::Value as Json;

use crate::{DbTemplate, ErrorKind, LimitKind, StringTemplate, error::Error};

/// The field [`RestrictedBlade::render_db`] renders. PHP: `model_default_field`.
const DEFAULT_FIELD: &str = "content";

const MAX_SOURCE_BYTES: usize = 64 * 1024;
const CACHE_ENTRIES: usize = 8;

struct Entry {
    scope: Option<Box<str>>,
    source: Box<str>,
    env: Arc<Mutex<RestrictedEnvironment>>,
}

/// Renders Blade templates from authors you do not trust.
///
/// A template here is not code. It runs as a small, fixed language over the JSON data it is
/// given, and nothing else: oxblade's restricted policy admits it before anything runs and
/// refuses whatever the policy does not list. PHP's two packages have no such mode; it is
/// added here for templates that come from users, such as a field its readers can write.
///
/// The language:
///
/// - Literal text, `@@`, `@verbatim … @endverbatim` and Blade comments.
/// - `{{ expr }}` and `{{{ expr }}}`, both HTML-escaped, including existing entities. The
///   value must be a scalar or null; null prints nothing.
/// - `@if … @elseif … @else … @endif` and `@unless … @endunless`.
/// - `@foreach (item in items) … @endforeach` and `@forelse (item in items) … @empty …
///   @endforelse`, over a JSON array of the data.
/// - `@checked`, `@selected`, `@disabled`, `@readonly`, `@required` and `@bool`.
/// - Expressions of literals, fields of the data and loop items, `!`, `??`, `&&`, `||`,
///   `==` and `!=`.
///
/// A field or an index that is not there is an error, unless the lookup is optional or `??`
/// follows it. `a?.b` and `items[3]?.x` give null for what is missing, so `{{ a?.b }}` prints
/// nothing; `{{ a?.b ?? 'none' }}` and `{{ missing ?? 'none' }}` print the fallback.
///
/// Everything else is refused: raw `{!! … !!}`, `@php`, `@let` and `@code`, every function
/// and method call, `@include`, components, sections, `@for` and `@while`, arithmetic.
///
/// What it does not do: sanitize markup. The template's own literal text is markup, and the
/// author chooses the context each echo sits in. Escape or isolate the output when hostile
/// authors write content that other users see.
///
/// The policy admits a source of at most 64 KiB and data at most 32 levels deep with
/// at most 4096 entries in one container and 16 384 values in all. The engine keeps
/// up to eight admitted programs keyed by optional caller scope and the exact source bytes
/// under this engine's fixed compile policy. It evicts the least recently used entry that has
/// no active callers. Use [`Self::render_scoped`] to isolate tenants sharing one engine
/// instance (`render`, `render_str`, and `render_db` use the unscoped slot namespace). A new
/// entry receives a limit error when all slots are in use.
///
/// ```
/// use oxblade_string::RestrictedBlade;
///
/// let blade = RestrictedBlade::new();
/// let html = blade
///     .render_str("Hello {{ name }}", &serde_json::json!({ "name": "<Ada>" }))
///     .unwrap();
/// assert_eq!(html, "Hello &lt;Ada&gt;");
///
/// // A template that tries to run code is refused, and renders nothing.
/// assert!(blade.render_str("{!! name !!}", &serde_json::json!({ "name": "x" })).is_err());
/// ```
pub struct RestrictedBlade {
    policy: RestrictedPolicy,
    entries: Mutex<VecDeque<Entry>>,
    checker: Mutex<RestrictedEnvironment>,
}

impl Default for RestrictedBlade {
    fn default() -> Self {
        Self::new()
    }
}

impl RestrictedBlade {
    /// A restricted engine under oxblade's restricted policy v1, with no registrations.
    #[must_use]
    pub fn new() -> Self {
        let policy = RestrictedPolicy::v1();
        Self {
            policy,
            entries: Mutex::new(VecDeque::with_capacity(CACHE_ENTRIES)),
            checker: Mutex::new(EnvironmentBuilder::restricted(policy).build()),
        }
    }

    /// Checks a template without rendering it. Fails on the first construct the policy
    /// refuses, with its line and column.
    pub fn check_str(&self, template: &str) -> Result<(), Error> {
        Self::check_source_size(template)?;
        let env = self.entry(None, template, false)?;
        env.as_deref()
            .unwrap_or(&self.checker)
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .check_str(template)
            .map_err(Error::from)
    }

    /// Renders a template with a JSON object as its data.
    pub fn render_str(&self, template: &str, data: &Json) -> Result<String, Error> {
        self.render_source(None, template, data)
    }

    /// Renders a template under a caller-supplied cache scope (such as a tenant identifier) so
    /// distinct callers sharing one [`RestrictedBlade`] instance do not share cached slots.
    pub fn render_scoped(&self, scope: &str, template: &str, data: &Json) -> Result<String, Error> {
        self.render_source(Some(scope), template, data)
    }

    /// Renders a template with a JSON object as its data. Its cache key, reuse time and
    /// reference key have no effect here. To isolate cache slots across callers sharing one
    /// instance, use [`Self::render_scoped`].
    pub fn render(&self, template: &StringTemplate, data: &Json) -> Result<String, Error> {
        self.render_source(None, template.source(), data)
    }

    /// Renders the `content` field of a model. PHP's default field: `model_default_field`.
    pub fn render_db(&self, model: &dyn DbTemplate, data: &Json) -> Result<String, Error> {
        self.render_db_field(model, DEFAULT_FIELD, data)
    }

    /// Renders one field of a model.
    pub fn render_db_field(&self, model: &dyn DbTemplate, field: &str, data: &Json) -> Result<String, Error> {
        let Some(source) = model.field(field) else {
            return Err(Error::missing_field(field));
        };
        self.render_source(None, &source, data)
    }

    fn render_source(&self, scope: Option<&str>, source: &str, data: &Json) -> Result<String, Error> {
        let Some(fields) = data.as_object() else {
            return Err(Error::new(ErrorKind::InvalidData(
                "view data must be a JSON object".to_owned(),
            )));
        };
        if scope.is_some_and(|key| key.len() > crate::cache::MAX_KEY_BYTES) {
            return Err(Error::config("a cache key is at most 1024 bytes"));
        }
        Self::check_source_size(source)?;
        let Some(env) = self.entry(scope, source, true)? else {
            return Err(Error::new(ErrorKind::Limit(LimitKind::Render)));
        };
        env.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .render_str(source, fields)
            .map_err(|error| {
                // The policy bounds and validates numbers along with the rest of the
                // input. Preserve the crate's public error classification.
                if error.message.starts_with("restricted.number-out-of-range") {
                    Error::new(ErrorKind::InvalidData(error.to_string()))
                } else {
                    Error::from(error)
                }
            })
    }

    fn check_source_size(source: &str) -> Result<(), Error> {
        if source.len() > MAX_SOURCE_BYTES {
            return Err(Error::new(ErrorKind::Limit(LimitKind::TemplateBytes)));
        }
        Ok(())
    }

    fn entry(
        &self,
        scope: Option<&str>,
        source: &str,
        insert: bool,
    ) -> Result<Option<Arc<Mutex<RestrictedEnvironment>>>, Error> {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) = entries
            .iter()
            .position(|entry| entry.scope.as_deref() == scope && entry.source.as_ref() == source)
            && let Some(entry) = entries.remove(index)
        {
            let env = Arc::clone(&entry.env);
            entries.push_back(entry);
            return Ok(Some(env));
        }
        if !insert {
            return Ok(None);
        }
        let evicted = if entries.len() == CACHE_ENTRIES {
            let Some(index) = entries
                .iter()
                .position(|entry| Arc::strong_count(&entry.env) == 1)
            else {
                return Err(Error::new(ErrorKind::Limit(LimitKind::Render)));
            };
            entries.remove(index)
        } else {
            None
        };
        let env = Arc::new(Mutex::new(EnvironmentBuilder::restricted(self.policy).build()));
        entries.push_back(Entry {
            scope: scope.map(Into::into),
            source: source.into(),
            env: Arc::clone(&env),
        });
        // Neither the compiler nor program teardown runs under the cache lock.
        drop(entries);
        drop(evicted);
        Ok(Some(env))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_sources_reuse_their_slots_and_engines_keep_separate_caches() {
        let blade = RestrictedBlade::new();
        let other = RestrictedBlade::new();
        let first = StringTemplate::new("one {{ x }}").with_cache_key("shared");
        let second = StringTemplate::new("two {{ x }}").with_cache_key("shared");
        let data = json!({"x": 1});

        assert_eq!(blade.render(&first, &data).unwrap(), "one 1");
        let first_slot = blade.entry(None, first.source(), false).unwrap().unwrap();
        assert_eq!(blade.render(&second, &data).unwrap(), "two 1");
        assert_eq!(
            blade.render_str(first.source(), &json!({"x": 2})).unwrap(),
            "one 2"
        );
        assert!(Arc::ptr_eq(
            &first_slot,
            &blade.entry(None, first.source(), false).unwrap().unwrap(),
        ));
        assert!(!Arc::ptr_eq(
            &first_slot,
            &blade.entry(None, second.source(), false).unwrap().unwrap(),
        ));
        assert!(other.entry(None, first.source(), false).unwrap().is_none());
        assert_eq!(other.render(&first, &data).unwrap(), "one 1");
        assert!(!Arc::ptr_eq(
            &first_slot,
            &other.entry(None, first.source(), false).unwrap().unwrap(),
        ));

        let wide = json!({"x": vec![Json::Null; 4097]});
        assert!(blade.render(&first, &wide).unwrap_err().is_limit());
    }

    #[test]
    fn callers_with_different_scopes_do_not_share_cache_slots() {
        let blade = RestrictedBlade::new();
        let source = "Hello {{ name }}";

        assert_eq!(
            blade
                .render_scoped("tenant-a", source, &json!({"name": "Ada"}))
                .unwrap(),
            "Hello Ada"
        );
        let slot_a = blade.entry(Some("tenant-a"), source, false).unwrap().unwrap();
        assert_eq!(
            blade
                .render_scoped("tenant-b", source, &json!({"name": "Grace"}))
                .unwrap(),
            "Hello Grace"
        );
        let slot_b = blade.entry(Some("tenant-b"), source, false).unwrap().unwrap();
        assert!(!Arc::ptr_eq(&slot_a, &slot_b));
        assert!(blade.entry(None, source, false).unwrap().is_none());

        assert_eq!(
            blade
                .render_scoped("tenant-a", source, &json!({"name": "Lin"}))
                .unwrap(),
            "Hello Lin"
        );
        assert!(Arc::ptr_eq(
            &slot_a,
            &blade.entry(Some("tenant-a"), source, false).unwrap().unwrap(),
        ));

        let oversize = "x".repeat(crate::cache::MAX_KEY_BYTES + 1);
        assert!(blade.render_scoped(&oversize, source, &json!({})).is_err());
    }

    #[test]
    fn eviction_respects_recency_and_leaves_in_use_slots_pinned() {
        let blade = RestrictedBlade::new();
        let data = json!({});
        for i in 0..CACHE_ENTRIES {
            blade.render_str(&i.to_string(), &data).unwrap();
        }
        let pinned = blade.entry(None, "0", false).unwrap().unwrap();
        blade.render_str("1", &data).unwrap();
        blade.check_str("checked only").unwrap();
        assert!(blade.entry(None, "checked only", false).unwrap().is_none());
        blade.render_str("new", &data).unwrap();
        assert!(blade.entry(None, "2", false).unwrap().is_none());
        assert_eq!(blade.entries.lock().unwrap().len(), CACHE_ENTRIES);
        assert!(Arc::ptr_eq(
            &pinned,
            &blade.entry(None, "0", false).unwrap().unwrap()
        ));

        let in_use: Vec<_> = (0..CACHE_ENTRIES)
            .filter(|&i| i != 2)
            .map(|i| blade.entry(None, &i.to_string(), false).unwrap().unwrap())
            .chain(std::iter::once(blade.entry(None, "new", false).unwrap().unwrap()))
            .collect();
        assert!(blade.render_str("too busy", &data).unwrap_err().is_limit());
        drop(in_use);
        assert_eq!(blade.render_str("too busy", &data).unwrap(), "too busy");
    }

    #[test]
    fn concurrent_renders_of_warm_and_cold_sources_use_their_own_data() {
        use std::{sync::Barrier, thread};

        let blade = RestrictedBlade::new();
        let barrier = Barrier::new(8);
        thread::scope(|scope| {
            let jobs: Vec<_> = (0..8)
                .map(|i| {
                    let blade = &blade;
                    let barrier = &barrier;
                    scope.spawn(move || {
                        barrier.wait();
                        for source in ["{{ x }}", "[{{ x }}]"] {
                            let expected = if source.starts_with('[') {
                                format!("[{i}]")
                            } else {
                                i.to_string()
                            };
                            assert_eq!(blade.render_str(source, &json!({"x": i})).unwrap(), expected);
                        }
                    })
                })
                .collect();
            for job in jobs {
                job.join().unwrap();
            }
        });
        assert_eq!(blade.entries.lock().unwrap().len(), 2);
    }

    #[test]
    fn the_language_renders_and_escapes() {
        let blade = RestrictedBlade::new();
        let data = json!({ "name": "<Ada>", "items": [{ "n": 1 }, { "n": 2 }], "ok": true });
        assert_eq!(
            blade.render_str("Hello {{ name }} {{{ name }}}", &data).unwrap(),
            "Hello &lt;Ada&gt; &lt;Ada&gt;"
        );
        assert_eq!(
            blade
                .render_str(
                    "@foreach (item in items)[{{ item.n }}]@endforeach @if(ok)yes @endif",
                    &data
                )
                .unwrap(),
            "[1][2] yes "
        );
        // An empty array takes the empty branch of @forelse, and skips a plain @foreach.
        let empty = json!({ "none": [] });
        assert_eq!(
            blade
                .render_str(
                    "@foreach (item in none)x @endforeach @forelse (item in none)a @empty none @endforelse",
                    &empty
                )
                .unwrap(),
            "  none "
        );
        // The iterable must be an array of the data.
        assert!(
            blade
                .render_str("@foreach (item in name)x @endforeach", &data)
                .is_err()
        );
        assert_eq!(
            blade
                .render_str(
                    "{{ missing ?? 'fallback' }} {{ !ok }} {{ ok && true || false }}",
                    &data
                )
                .unwrap(),
            "fallback false true"
        );
    }

    /// What the policy admits beyond the plain forms: the sixth inline directive, and
    /// lookups that may miss.
    #[test]
    fn optional_lookups_and_the_boolean_directive() {
        let blade = RestrictedBlade::new();
        let data = json!({ "a": { "c": 1 }, "items": [1], "ok": true, "off": false });
        // `?.` on a field or an index: what is missing is null.
        let error = blade.render_str("[{{ a.b }}]", &data).unwrap_err();
        assert!(error.to_string().contains("missing-field"), "{error}");
        assert_eq!(blade.render_str("{{ a?.b ?? 'none' }}", &data).unwrap(), "none");
        assert_eq!(blade.render_str("[{{ a?.c }}]", &data).unwrap(), "[1]");
        assert_eq!(blade.render_str("[{{ items[3]?.x }}]", &data).unwrap(), "[]");
        // Only that spelling: a trailing `?` and `?[` are refused.
        assert!(blade.render_str("{{ a.b? }}", &data).is_err());
        assert!(blade.render_str("{{ items?[0] }}", &data).is_err());
        // `@bool` prints its operand as `true` or `false`. It takes a boolean: null is refused.
        assert_eq!(
            blade.render_str("<i @bool(ok) @bool(off)>", &data).unwrap(),
            "<i true false>"
        );
        assert!(blade.render_str("@bool(a?.b)", &data).is_err());
    }

    #[test]
    fn what_the_policy_refuses_renders_nothing() {
        let blade = RestrictedBlade::new();
        let data = json!({ "name": "x", "items": [1] });
        for template in [
            "{!! name !!}",
            "@php echo 1; @endphp",
            "@let(mut n = 1){{ n }}",
            "@code(1)",
            "{{ name.upper() }}",
            "{{ upper(name) }}",
            "@include('view')",
            "<x-card/>",
            "@for(i in 0..3){{ i }}@endfor",
            "@while(true)x@endwhile",
            "@switch(name)@case('x')y@endswitch",
            "@extends('layout')",
            "@section('a')x@endsection",
            "@json(name)",
            "@lang(name)",
            "{{ 1 + 1 }}",
            "{{ dump(name) }}",
        ] {
            let rendered = blade.render_str(template, &data);
            assert!(rendered.is_err(), "{template:?} rendered {:?}", rendered.ok());
            assert!(
                blade.check_str(template).is_err(),
                "{template:?} passed the check"
            );
        }
    }

    #[test]
    fn failures_carry_a_location_and_data_must_be_an_object() {
        let blade = RestrictedBlade::new();
        let error = blade
            .render_str("a\nb {!! name !!}", &json!({ "name": "x" }))
            .unwrap_err();
        let text = error.to_string();
        assert!(text.contains(":2:"), "{text}");
        let error = blade.render_str("x", &json!([1])).unwrap_err();
        assert!(matches!(error.kind, crate::error::ErrorKind::InvalidData(_)));
        // An integer the engine would print wrongly is refused, as on the other engine.
        let error = blade
            .render_str("{{ n }}", &json!({ "n": u64::MAX }))
            .unwrap_err();
        assert!(matches!(error.kind, crate::error::ErrorKind::InvalidData(_)));
        assert_eq!(
            blade.render_str("{{ n }}", &json!({ "n": i64::MAX })).unwrap(),
            "9223372036854775807"
        );
    }

    #[test]
    fn conditions_literal_blocks_boolean_directives_and_options() {
        let blade = RestrictedBlade::new();
        let data = json!({ "yes": true, "no": false, "value": "&lt;" });
        let cases = [
            (
                "@@if @verbatim{{ untouched }}@endverbatim {{-- discarded --}}{{ value }}",
                "@if {{ untouched }} &amp;lt;",
            ),
            (
                "@if(no) wrong @elseif(yes) correct @else wrong @endif @unless(no) unless @endunless",
                " correct   unless ",
            ),
            (
                "@checked(yes)|@selected(yes)|@disabled(yes)|@readonly(yes)|@required(yes)|@bool(no)",
                "checked|selected|disabled|readonly|required|false",
            ),
            (
                "@checked(no)|@selected(no)|@disabled(no)|@readonly(no)|@required(no)|@bool(yes)",
                "|||||true",
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(blade.render_str(source, &data).unwrap(), expected, "{source}");
        }

        let template = StringTemplate::new("{{ value }}")
            .with_cache_key("x".repeat(2048))
            .with_ref_key("unused")
            .with_expires_after(std::time::Duration::ZERO);
        assert_eq!(blade.render(&template, &data).unwrap(), "&amp;lt;");
    }

    #[test]
    fn a_model_field_renders_under_the_policy() {
        use std::borrow::Cow;
        struct Page {
            content: &'static str,
        }
        impl DbTemplate for Page {
            fn field(&self, name: &str) -> Option<Cow<'_, str>> {
                (name == "content").then_some(Cow::Borrowed(self.content))
            }
            fn table(&self) -> Cow<'_, str> {
                "pages".into()
            }
            fn id(&self) -> Cow<'_, str> {
                "1".into()
            }
            fn updated_at(&self) -> Option<i64> {
                None
            }
        }
        let blade = RestrictedBlade::new();
        let page = Page {
            content: "Hi {{ name }}",
        };
        assert_eq!(
            blade
                .render_db_field(&page, "content", &json!({ "name": "Ada" }))
                .unwrap(),
            "Hi Ada"
        );
        let requested = format!("x{}", "é".repeat(40));
        let error = blade.render_db_field(&page, &requested, &json!({})).unwrap_err();
        assert_eq!(
            error.kind,
            crate::ErrorKind::MissingField {
                field: requested.clone()
            }
        );
        assert_eq!(
            error.message(),
            format!("the model has no string field `x{}`", "é".repeat(31))
        );
        let page = Page {
            content: "{!! name !!}",
        };
        assert!(blade.render_db(&page, &json!({ "name": "Ada" })).is_err());
    }
}
