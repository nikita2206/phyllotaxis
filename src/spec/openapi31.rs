//! OpenAPI 3.1 support. The `openapiv3` model holds OpenAPI 3.0, whose Schema Object is a
//! JSON Schema dialect that 3.1 replaced with JSON Schema 2020-12. This module rewrites the
//! 2020-12 forms the 3.0 model cannot hold into their 3.0 equivalents, in place, so a 3.1
//! document loads and every view keeps the information:
//!
//! - `type: [T, "null"]`, an `anyOf`/`oneOf` branch `{type: "null"}`, and `type: "null"`
//!   become `nullable: true`; a lone remaining branch is merged into the schema, or wrapped
//!   as `allOf: [{$ref}]` when it is a reference.
//! - `type: [A, B]` becomes `anyOf` with one branch per type, each with its own keywords.
//! - Numeric `exclusiveMinimum`/`exclusiveMaximum` become `minimum`/`maximum` with the
//!   boolean flag, unless an inclusive bound is stricter.
//! - `const` becomes a one-value `enum`; a schema's `examples` array gives `example`.
//! - `contentEncoding: base64` and `contentMediaType` give `format: byte` and `binary`.
//! - Boolean schemas become `{}` and `{not: {}}`.
//! - A `$ref` with sibling keywords becomes `allOf: [{$ref}]` beside them, as 3.0 ignores
//!   a reference's siblings.
//! - A document without `paths` (allowed in 3.1) gets an empty one.
//!
//! The `openapi` version string is kept, so views still report 3.1.

use serde_json::{json, Map, Value};

const METHODS: &[&str] = &[
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

/// Keywords whose values are maps from names to schemas.
const SCHEMA_MAPS: &[&str] = &[
    "properties",
    "patternProperties",
    "$defs",
    "definitions",
    "dependentSchemas",
];

/// Keywords whose values are one schema. `additionalProperties` is handled apart: its
/// boolean form is valid 3.0.
const SCHEMA_VALUES: &[&str] = &[
    "items",
    "not",
    "contains",
    "if",
    "then",
    "else",
    "propertyNames",
    "unevaluatedItems",
    "unevaluatedProperties",
];

/// Keywords whose values are lists of schemas.
const SCHEMA_LISTS: &[&str] = &["allOf", "anyOf", "oneOf", "prefixItems"];

/// Keywords that only constrain one `type`, so a `type` list hands them to that type's branch.
const TYPE_KEYWORDS: &[(&str, &[&str])] = &[
    (
        "string",
        &[
            "minLength",
            "maxLength",
            "pattern",
            "format",
            "contentEncoding",
            "contentMediaType",
        ],
    ),
    (
        "number",
        &[
            "minimum",
            "maximum",
            "exclusiveMinimum",
            "exclusiveMaximum",
            "multipleOf",
            "format",
        ],
    ),
    (
        "integer",
        &[
            "minimum",
            "maximum",
            "exclusiveMinimum",
            "exclusiveMaximum",
            "multipleOf",
            "format",
        ],
    ),
    (
        "array",
        &[
            "items",
            "prefixItems",
            "minItems",
            "maxItems",
            "uniqueItems",
            "contains",
        ],
    ),
    (
        "object",
        &[
            "properties",
            "required",
            "additionalProperties",
            "patternProperties",
            "minProperties",
            "maxProperties",
        ],
    ),
];

/// Whether `doc` declares an OpenAPI 3.1 version.
pub(super) fn declares_version_three_one(doc: &Value) -> bool {
    doc.get("openapi")
        .and_then(Value::as_str)
        .is_some_and(|version| version == "3.1" || version.starts_with("3.1."))
}

/// Rewrites an already-bundled OpenAPI 3.1 document into forms the OpenAPI 3.0 model holds.
pub(super) fn convert(mut doc: Value) -> Value {
    let Some(root) = doc.as_object_mut() else {
        return doc;
    };
    root.entry("paths").or_insert_with(|| json!({}));
    for_names(root.get_mut("paths"), path_item);
    for_names(root.get_mut("webhooks"), path_item);
    if let Some(components) = root.get_mut("components").and_then(Value::as_object_mut) {
        for_names(components.get_mut("schemas"), schema);
        for_names(components.get_mut("parameters"), parameter);
        for_names(components.get_mut("headers"), parameter);
        for_names(components.get_mut("requestBodies"), request_body);
        for_names(components.get_mut("responses"), response);
        for_names(components.get_mut("callbacks"), callback);
        for_names(components.get_mut("pathItems"), path_item);
    }
    doc
}

/// Applies `f` to every entry of a name map, skipping `x-` extensions.
fn for_names(map: Option<&mut Value>, f: fn(&mut Value)) {
    if let Some(map) = map.and_then(Value::as_object_mut) {
        for (name, value) in map.iter_mut() {
            if !name.starts_with("x-") {
                f(value);
            }
        }
    }
}

fn for_each(list: Option<&mut Value>, f: fn(&mut Value)) {
    if let Some(list) = list.and_then(Value::as_array_mut) {
        list.iter_mut().for_each(f);
    }
}

fn path_item(item: &mut Value) {
    let Some(item) = item.as_object_mut() else {
        return;
    };
    for_each(item.get_mut("parameters"), parameter);
    for method in METHODS {
        if let Some(operation) = item.get_mut(*method).and_then(Value::as_object_mut) {
            for_each(operation.get_mut("parameters"), parameter);
            if let Some(body) = operation.get_mut("requestBody") {
                request_body(body);
            }
            for_names(operation.get_mut("responses"), response);
            for_names(operation.get_mut("callbacks"), callback);
        }
    }
}

fn callback(callback: &mut Value) {
    for_names(Some(callback), path_item);
}

/// A Parameter or Header Object: a `schema`, or a `content` map.
fn parameter(parameter: &mut Value) {
    let Some(parameter) = parameter.as_object_mut() else {
        return;
    };
    if let Some(value) = parameter.get_mut("schema") {
        schema(value);
    }
    content(parameter.get_mut("content"));
}

fn request_body(body: &mut Value) {
    if let Some(body) = body.as_object_mut() {
        content(body.get_mut("content"));
    }
}

fn response(response: &mut Value) {
    let Some(response) = response.as_object_mut() else {
        return;
    };
    for_names(response.get_mut("headers"), parameter);
    content(response.get_mut("content"));
}

fn content(content: Option<&mut Value>) {
    let Some(content) = content.and_then(Value::as_object_mut) else {
        return;
    };
    for media_type in content.values_mut().filter_map(Value::as_object_mut) {
        if let Some(value) = media_type.get_mut("schema") {
            schema(value);
        }
        if let Some(encodings) = media_type
            .get_mut("encoding")
            .and_then(Value::as_object_mut)
        {
            for encoding in encodings.values_mut().filter_map(Value::as_object_mut) {
                for_names(encoding.get_mut("headers"), parameter);
            }
        }
    }
}

/// Rewrites one Schema Object and everything below it.
fn schema(value: &mut Value) {
    match value {
        Value::Bool(true) => *value = json!({}),
        Value::Bool(false) => *value = json!({"not": {}}),
        Value::Object(map) => {
            // Null branches first: merging the one left over brings its keywords up here,
            // and those are rewritten with the rest below.
            while unwrap_nullable_composition(map) {}
            split_type_list(map);
            children(map);
            wrap_ref_with_siblings(map);
            if map.get("type").and_then(Value::as_str) == Some("null") {
                map.remove("type");
                map.insert("nullable".into(), Value::Bool(true));
                map.insert("enum".into(), json!([null]));
            }
            const_to_enum(map);
            exclusive_bound(map, "exclusiveMinimum", "minimum", |bound, inclusive| {
                inclusive > bound
            });
            exclusive_bound(map, "exclusiveMaximum", "maximum", |bound, inclusive| {
                inclusive < bound
            });
            if let Some(Value::Array(examples)) = map.remove("examples") {
                if let Some(first) = examples.into_iter().next() {
                    map.entry("example").or_insert(first);
                }
            }
            content_format(map);
        }
        _ => {}
    }
}

fn children(map: &mut Map<String, Value>) {
    for key in SCHEMA_MAPS {
        if let Some(schemas) = map.get_mut(*key).and_then(Value::as_object_mut) {
            schemas.values_mut().for_each(schema);
        }
    }
    for key in SCHEMA_VALUES {
        if let Some(value) = map.get_mut(*key) {
            schema(value);
        }
    }
    if let Some(value @ Value::Object(_)) = map.get_mut("additionalProperties") {
        schema(value);
    }
    for key in SCHEMA_LISTS {
        for_each(map.get_mut(*key), schema);
    }
}

/// Whether `value` admits only `null`: `{type: "null"}`, `{type: ["null"]}`, `{const: null}`
/// or `{enum: [null]}`.
fn is_null_schema(value: &Value) -> bool {
    let Some(map) = value.as_object() else {
        return false;
    };
    match map.get("type") {
        Some(Value::String(t)) => return t == "null",
        Some(Value::Array(types)) => return !types.is_empty() && types.iter().all(|t| t == "null"),
        _ => {}
    }
    map.get("const").is_some_and(Value::is_null)
        || map
            .get("enum")
            .and_then(Value::as_array)
            .is_some_and(|values| values.len() == 1 && values[0].is_null())
}

/// Drops `null` branches of `anyOf`/`oneOf` in favor of `nullable: true`. A lone branch left
/// over is merged into the schema; a reference is kept as `allOf: [{$ref}]`, the 3.0 idiom
/// for a reference with keywords beside it. Returns whether it changed anything, as a
/// merged branch can bring its own nullable composition.
fn unwrap_nullable_composition(map: &mut Map<String, Value>) -> bool {
    let mut changed = false;
    for key in ["anyOf", "oneOf"] {
        let Some(Value::Array(branches)) = map.get(key) else {
            continue;
        };
        if !branches.iter().any(is_null_schema) {
            continue;
        }
        let Some(Value::Array(branches)) = map.remove(key) else {
            unreachable!()
        };
        let mut rest: Vec<Value> = branches
            .into_iter()
            .filter(|b| !is_null_schema(b))
            .collect();
        changed = true;
        map.insert("nullable".into(), Value::Bool(true));
        match rest.len() {
            0 => {
                map.insert("enum".into(), json!([null]));
            }
            1 if !map.contains_key("anyOf") && !map.contains_key("oneOf") => {
                let branch = rest.pop().unwrap();
                match branch {
                    Value::Object(branch) if branch.contains_key("$ref") && branch.len() == 1 => {
                        all_of(map).insert(0, Value::Object(branch));
                    }
                    Value::Object(branch) => {
                        // The schema's own keywords (title, default, description) win: they
                        // describe this use, the branch describes the type.
                        for (k, v) in branch {
                            map.entry(k).or_insert(v);
                        }
                    }
                    other => {
                        map.insert(key.into(), json!([other]));
                    }
                }
            }
            _ => {
                map.insert(key.into(), Value::Array(rest));
            }
        }
    }
    changed
}

fn all_of(map: &mut Map<String, Value>) -> &mut Vec<Value> {
    let entry = map.entry("allOf").or_insert_with(|| json!([]));
    if !entry.is_array() {
        *entry = json!([]);
    }
    entry.as_array_mut().unwrap()
}

/// `type: [T, "null"]` becomes `type: T` with `nullable: true`; several types become one
/// `anyOf` branch per type, each taking the keywords that constrain it.
fn split_type_list(map: &mut Map<String, Value>) {
    let Some(Value::Array(types)) = map.get("type") else {
        return;
    };
    let mut types: Vec<String> = types
        .iter()
        .filter_map(Value::as_str)
        .map(String::from)
        .collect();
    let nullable = types.iter().any(|t| t == "null");
    types.retain(|t| t != "null");
    map.remove("type");
    if nullable {
        map.insert("nullable".into(), Value::Bool(true));
    }
    match types.len() {
        0 if nullable => {
            map.insert("type".into(), Value::String("null".into()));
        }
        0 => {}
        1 => {
            map.insert("type".into(), Value::String(types.remove(0)));
        }
        _ => {
            let branches: Vec<Value> = types
                .iter()
                .map(|t| {
                    let mut branch = Map::new();
                    branch.insert("type".into(), Value::String(t.clone()));
                    let keywords = TYPE_KEYWORDS
                        .iter()
                        .find(|(name, _)| name == t)
                        .map_or(&[][..], |(_, k)| k);
                    for keyword in keywords.iter().copied() {
                        if let Some(v) = map.get(keyword) {
                            branch.insert(keyword.into(), v.clone());
                        }
                    }
                    Value::Object(branch)
                })
                .collect();
            for (_, keywords) in TYPE_KEYWORDS {
                for keyword in keywords.iter().copied() {
                    map.remove(keyword);
                }
            }
            if map.contains_key("anyOf") {
                // Both apply, so the type branches join the existing ones under allOf.
                all_of(map).push(json!({"anyOf": branches}));
            } else {
                map.insert("anyOf".into(), Value::Array(branches));
            }
        }
    }
}

fn wrap_ref_with_siblings(map: &mut Map<String, Value>) {
    if map.len() < 2 {
        return;
    }
    if let Some(reference) = map.remove("$ref") {
        all_of(map).insert(0, json!({"$ref": reference}));
    }
}

fn const_to_enum(map: &mut Map<String, Value>) {
    if let Some(value) = map.remove("const") {
        if value.is_null() {
            map.insert("nullable".into(), Value::Bool(true));
        }
        map.entry("enum").or_insert_with(|| json!([value]));
    }
}

/// A numeric `exclusive` bound becomes `inclusive_key` plus `exclusive: true`, unless the
/// inclusive bound is already stricter (`stricter(bound, inclusive)`), which then stands alone.
fn exclusive_bound(
    map: &mut Map<String, Value>,
    exclusive: &str,
    inclusive_key: &str,
    stricter: fn(f64, f64) -> bool,
) {
    let Some(Value::Number(bound)) = map.get(exclusive).cloned() else {
        return;
    };
    let inclusive = map.get(inclusive_key).and_then(Value::as_f64);
    match (bound.as_f64(), inclusive) {
        (Some(b), Some(i)) if stricter(b, i) => {
            map.remove(exclusive);
        }
        _ => {
            map.insert(inclusive_key.into(), Value::Number(bound));
            map.insert(exclusive.into(), Value::Bool(true));
        }
    }
}

fn content_format(map: &mut Map<String, Value>) {
    if map.get("type").and_then(Value::as_str) != Some("string") || map.contains_key("format") {
        return;
    }
    let format = match (
        map.get("contentEncoding").and_then(Value::as_str),
        map.get("contentMediaType"),
    ) {
        (Some("base64"), _) => "byte",
        (None, Some(_)) => "binary",
        _ => return,
    };
    map.insert("format".into(), Value::String(format.into()));
}
