//! Templates from authors you do not trust, under oxblade's restricted policy.

use oxblade::engine::{EnvironmentBuilder, RestrictedEnvironment, RestrictedPolicy};
use serde_json::Value as Json;

use crate::{DbTemplate, StringTemplate, data, error::Error};

/// The field [`RestrictedBlade::render_db`] renders. PHP: `model_default_field`.
const DEFAULT_FIELD: &str = "content";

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
/// The policy fixes its own ceilings, and this crate adds none: a template of at most
/// 64 KiB, data at most 32 levels deep with at most 4096 entries in one container and
/// 16 384 values in all. Cache keys and reuse times have no effect: oxblade keeps one
/// admitted program per restricted engine.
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
    env: RestrictedEnvironment,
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
        Self {
            env: EnvironmentBuilder::restricted(RestrictedPolicy::v1()).build(),
        }
    }

    /// Checks a template without rendering it. Fails on the first construct the policy
    /// refuses, with its line and column.
    pub fn check_str(&self, template: &str) -> Result<(), Error> {
        self.env.check_str(template).map_err(Error::from)
    }

    /// Renders a template with a JSON object as its data.
    pub fn render_str(&self, template: &str, data: &Json) -> Result<String, Error> {
        self.render_source(template, data)
    }

    /// Renders a template with a JSON object as its data. Its cache key, reuse time and
    /// reference key have no effect here.
    pub fn render(&self, template: &StringTemplate, data: &Json) -> Result<String, Error> {
        self.render_source(template.source(), data)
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
        self.render_source(&source, data)
    }

    fn render_source(&self, source: &str, data: &Json) -> Result<String, Error> {
        let Some(fields) = data.as_object() else {
            return Err(Error::new(crate::error::ErrorKind::InvalidData(
                "view data must be a JSON object".to_owned(),
            )));
        };
        // The policy checks the data for size. A number the engine prints wrongly is
        // refused here, as on the other engine.
        data::check_numbers(data)?;
        self.env.render_str(source, fields).map_err(Error::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
