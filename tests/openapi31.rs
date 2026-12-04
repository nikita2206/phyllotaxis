//! OpenAPI 3.1 support: phyllotaxis rewrites the JSON Schema 2020-12 forms of a 3.1
//! document into OpenAPI 3.0 ones when it loads it, so every view works on either version.

use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/openapi31.yaml");

/// Converts `schemas` as the components of a 3.1 document and checks that the result
/// deserializes into the 3.0 model.
fn convert_schemas(schemas: Value) -> Value {
    let doc = json!({
        "openapi": "3.1.0",
        "info": {"title": "T", "version": "1"},
        "paths": {},
        "components": {"schemas": schemas},
    });
    let converted = phyllotaxis::spec::openapi31_to_openapi30(doc);
    serde_json::from_value::<openapiv3::OpenAPI>(converted.clone())
        .expect("converted document should load as OpenAPI 3.0");
    converted["components"]["schemas"].clone()
}

fn convert_schema(schema: Value) -> Value {
    convert_schemas(json!({"S": schema}))["S"].clone()
}

fn run(args: &[&str]) -> (String, String, i32) {
    let home = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_phyllotaxis"))
        .args(["--doc", FIXTURE])
        .args(args)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")))
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env_remove("PHYLLOTAXIS_DOCUMENT")
        .output()
        .expect("failed to run phyllotaxis binary");
    (
        String::from_utf8_lossy(&output.stdout).to_string(),
        String::from_utf8_lossy(&output.stderr).to_string(),
        output.status.code().unwrap_or(-1),
    )
}

fn run_json(args: &[&str]) -> Value {
    let mut full = args.to_vec();
    full.push("--json");
    let (stdout, stderr, code) = run(&full);
    assert_eq!(code, 0, "phyllotaxis {args:?} failed: {stdout}{stderr}");
    serde_json::from_str(&stdout).expect("stdout should be JSON")
}

fn field<'a>(fields: &'a Value, name: &str) -> &'a Value {
    fields
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .unwrap_or_else(|| panic!("no field {name} in {fields}"))
}

#[test]
fn numeric_exclusive_bounds_become_flagged_bounds() {
    let s =
        convert_schema(json!({"type": "number", "exclusiveMinimum": 0, "exclusiveMaximum": 1.5}));
    assert_eq!(
        s,
        json!({"type": "number", "minimum": 0, "exclusiveMinimum": true, "maximum": 1.5, "exclusiveMaximum": true})
    );
}

#[test]
fn a_stricter_inclusive_bound_replaces_the_exclusive_one() {
    let s = convert_schema(
        json!({"type": "integer", "minimum": 5, "exclusiveMinimum": 1, "maximum": 3, "exclusiveMaximum": 3}),
    );
    // minimum 5 is stricter than > 1; < 3 is stricter than <= 3.
    assert_eq!(
        s,
        json!({"type": "integer", "minimum": 5, "maximum": 3, "exclusiveMaximum": true})
    );
}

#[test]
fn a_nullable_any_of_merges_its_branch_and_keeps_the_schemas_own_keywords() {
    let s = convert_schema(json!({
        "anyOf": [{"type": "string", "maxLength": 160, "description": "A string"}, {"type": "null"}],
        "title": "Note",
        "description": "Shown on the slip.",
        "default": null,
    }));
    assert_eq!(
        s,
        json!({"type": "string", "maxLength": 160, "nullable": true, "title": "Note", "description": "Shown on the slip.", "default": null})
    );
}

#[test]
fn a_nullable_reference_becomes_a_nullable_all_of_wrapper() {
    let s = convert_schema(
        json!({"oneOf": [{"type": "null"}, {"$ref": "#/components/schemas/A"}], "description": "d"}),
    );
    assert_eq!(
        s,
        json!({"allOf": [{"$ref": "#/components/schemas/A"}], "nullable": true, "description": "d"})
    );
}

#[test]
fn a_nullable_composition_with_several_branches_keeps_them() {
    let s = convert_schema(
        json!({"anyOf": [{"type": "string"}, {"type": "integer"}, {"type": "null"}]}),
    );
    assert_eq!(
        s,
        json!({"anyOf": [{"type": "string"}, {"type": "integer"}], "nullable": true})
    );
}

#[test]
fn a_type_list_with_null_becomes_nullable() {
    let s = convert_schema(json!({"type": ["string", "null"], "format": "date-time"}));
    assert_eq!(
        s,
        json!({"type": "string", "format": "date-time", "nullable": true})
    );
}

#[test]
fn a_type_list_splits_into_branches_that_take_their_own_keywords() {
    let s = convert_schema(
        json!({"type": ["string", "integer"], "maxLength": 8, "exclusiveMinimum": 100, "description": "d"}),
    );
    assert_eq!(
        s,
        json!({
            "anyOf": [
                {"type": "string", "maxLength": 8},
                {"type": "integer", "minimum": 100, "exclusiveMinimum": true},
            ],
            "description": "d",
        })
    );
}

#[test]
fn null_only_schemas_become_a_nullable_null_enum() {
    let schemas = convert_schemas(json!({
        "Type": {"type": "null"},
        "Const": {"const": null},
        "Composition": {"anyOf": [{"type": "null"}]},
    }));
    for name in ["Type", "Const", "Composition"] {
        assert_eq!(
            schemas[name],
            json!({"nullable": true, "enum": [null]}),
            "{name}"
        );
    }
}

#[test]
fn const_becomes_a_one_value_enum() {
    let s = convert_schema(json!({"type": "string", "const": "express"}));
    assert_eq!(s, json!({"type": "string", "enum": ["express"]}));
}

#[test]
fn schema_examples_give_the_first_as_example_but_media_type_examples_stay() {
    let doc = json!({
        "openapi": "3.1.1",
        "info": {"title": "T", "version": "1"},
        "paths": {"/a": {"get": {"responses": {"200": {
            "description": "ok",
            "content": {"application/json": {
                "schema": {"type": "string", "examples": ["Bob", "Ann"]},
                "examples": {"bob": {"value": "Bob"}},
            }},
        }}}}},
    });
    let converted = phyllotaxis::spec::openapi31_to_openapi30(doc);
    let media = &converted["paths"]["/a"]["get"]["responses"]["200"]["content"]["application/json"];
    assert_eq!(media["schema"], json!({"type": "string", "example": "Bob"}));
    assert_eq!(media["examples"], json!({"bob": {"value": "Bob"}}));
    assert_eq!(converted["openapi"], "3.1.1", "the version is kept");
}

#[test]
fn boolean_schemas_become_objects_but_additional_properties_flags_stay() {
    let s = convert_schema(json!({
        "type": "object",
        "properties": {"any": true, "never": false, "list": {"type": "array", "items": true}},
        "additionalProperties": false,
    }));
    assert_eq!(
        s,
        json!({
            "type": "object",
            "properties": {"any": {}, "never": {"not": {}}, "list": {"type": "array", "items": {}}},
            "additionalProperties": false,
        })
    );
}

#[test]
fn property_names_that_are_keywords_are_left_alone() {
    let s = convert_schema(
        json!({"type": "object", "properties": {"const": {"type": "string"}, "type": {"type": ["string", "null"]}}}),
    );
    assert_eq!(
        s,
        json!({"type": "object", "properties": {"const": {"type": "string"}, "type": {"type": "string", "nullable": true}}})
    );
}

#[test]
fn a_reference_with_siblings_keeps_them_beside_an_all_of() {
    let s = convert_schema(json!({"$ref": "#/components/schemas/A", "description": "d"}));
    assert_eq!(
        s,
        json!({"allOf": [{"$ref": "#/components/schemas/A"}], "description": "d"})
    );
}

#[test]
fn content_encoding_and_media_type_give_string_formats() {
    let schemas = convert_schemas(json!({
        "Base64": {"type": "string", "contentEncoding": "base64"},
        "Pdf": {"type": "string", "contentMediaType": "application/pdf"},
    }));
    assert_eq!(schemas["Base64"]["format"], "byte");
    assert_eq!(schemas["Pdf"]["format"], "binary");
}

#[test]
fn a_document_without_paths_loads() {
    let doc = json!({"openapi": "3.1.0", "info": {"title": "T", "version": "1"}, "webhooks": {}});
    let converted = phyllotaxis::spec::openapi31_to_openapi30(doc);
    serde_json::from_value::<openapiv3::OpenAPI>(converted).expect("should load");
}

#[test]
fn schema_detail_shows_converted_fields() {
    let detail = run_json(&["--schemas", "OrderRequest"]);
    let fields = &detail["fields"];
    assert_eq!(
        field(fields, "weight")["constraints"],
        json!([">0", "max:1"])
    );
    assert_eq!(field(fields, "quantity")["constraints"], json!(["min:5"]));

    let note = field(fields, "note");
    assert_eq!(
        (&note["type"], &note["nullable"]),
        (&json!("string"), &json!(true))
    );
    assert_eq!(note["constraints"], json!(["max:160"]));
    assert_eq!(note["description"], "Shown on the packing slip.");

    let address = field(fields, "address");
    assert_eq!(
        (&address["type"], &address["nullable"]),
        (&json!("Address"), &json!(true))
    );
    assert_eq!(address["nested_schema"], "Address");
    assert_eq!(
        address["description"],
        "Where to ship; the account's address when null."
    );

    let billing = field(fields, "billing");
    assert_eq!(
        (&billing["type"], &billing["nullable"]),
        (&json!("Address"), &json!(false))
    );
    assert_eq!(billing["description"], "Where to send the invoice.");

    assert_eq!(field(fields, "kind")["enum_values"], json!(["express"]));
    assert_eq!(field(fields, "thumbnail")["type"], "string/byte");
    assert_eq!(field(fields, "attachment")["type"], "binary");

    let order = run_json(&["--schemas", "Order"]);
    let cancelled = field(&order["fields"], "cancelled_at");
    assert_eq!(
        (&cancelled["type"], &cancelled["nullable"]),
        (&json!("string/date-time"), &json!(true))
    );
}

#[test]
fn endpoint_detail_and_search_work() {
    let endpoint = run_json(&["--endpoint", "POST", "/orders"]);
    let body = &endpoint["request_body"]["fields"];
    assert_eq!(field(body, "weight")["required"], true);
    assert_eq!(field(body, "address")["type_display"], "Address");

    let found = run_json(&["search", "order"]);
    assert!(
        found["endpoints"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["path"] == "/orders"),
        "{found}"
    );
}

#[test]
fn json_pointer_shows_the_document_as_written() {
    let weight = run_json(&[
        "--for",
        "/components/schemas/OrderRequest/properties/weight",
    ]);
    assert_eq!(
        weight,
        json!({"type": "number", "exclusiveMinimum": 0, "maximum": 1})
    );
}
