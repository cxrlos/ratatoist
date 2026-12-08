//! The `HYPOTHETICAL_*` fixtures against Todoist's OpenAPI spec, so a field
//! Todoist renames or retypes shows up here before a user misses its value.
//!
//! `openapi-map.json`, beside the fixtures, maps each part of a fixture to the
//! spec's schema for it, and lists the fixtures left out and why. With the
//! spec's path in `TODOIST_OPENAPI`, every mapped part is checked: each field
//! it has must be one the schema documents, of a type the schema allows.
//! `required` is not checked, as the fixtures carry only what ratatoist reads.
//! Without the variable that check is skipped, so `cargo test` stays offline.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/todoist");
const MAP: &str = "openapi-map.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    mapped: BTreeMap<String, MappedFixture>,
    excluded: BTreeMap<String, String>,
    unmapped: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MappedFixture {
    schemas: BTreeMap<String, Schemas>,
    #[serde(default)]
    unchecked: BTreeMap<String, String>,
    #[serde(default)]
    accepted: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Schemas {
    One(String),
    AnyOf(Vec<String>),
}

impl Schemas {
    fn pointers(&self) -> Vec<&str> {
        match self {
            Schemas::One(pointer) => vec![pointer],
            Schemas::AnyOf(pointers) => pointers.iter().map(String::as_str).collect(),
        }
    }
}

fn mapping() -> Mapping {
    let text = std::fs::read_to_string(Path::new(FIXTURES).join(MAP)).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn hypothetical_fixtures() -> BTreeMap<String, Value> {
    let mut fixtures = BTreeMap::new();
    for entry in std::fs::read_dir(FIXTURES).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        if name.starts_with("HYPOTHETICAL_") && name.ends_with(".json") {
            let text = std::fs::read_to_string(Path::new(FIXTURES).join(&name)).unwrap();
            fixtures.insert(name, serde_json::from_str(&text).unwrap());
        }
    }
    fixtures
}

/// What is wrong with the mapping itself, read against the fixtures alone.
fn mapping_problems(mapping: &Mapping, fixtures: &BTreeMap<String, Value>) -> Vec<String> {
    let mut problems = Vec::new();
    let listed: Vec<(&String, &str)> = mapping
        .mapped
        .keys()
        .map(|name| (name, "mapped"))
        .chain(mapping.excluded.keys().map(|name| (name, "excluded")))
        .chain(mapping.unmapped.keys().map(|name| (name, "unmapped")))
        .collect();
    for name in fixtures.keys() {
        let lists: Vec<&str> = listed
            .iter()
            .filter(|(listed, _)| *listed == name)
            .map(|(_, list)| *list)
            .collect();
        match lists.as_slice() {
            [] => problems.push(format!(
                "{name}: in none of mapped, excluded or unmapped in {MAP}"
            )),
            [_] => {}
            _ => problems.push(format!("{name}: in {} in {MAP}", lists.join(" and "))),
        }
    }
    for (name, _) in &listed {
        if !fixtures.contains_key(*name) {
            problems.push(format!("{name}: listed in {MAP} but no such fixture"));
        }
    }
    for (name, mapped) in &mapping.mapped {
        let Some(fixture) = fixtures.get(name) else {
            continue;
        };
        for selector in mapped.schemas.keys() {
            if let Err(problem) = select(fixture, selector) {
                problems.push(format!("{name}: {selector}: {problem}"));
            }
        }
        if mapped.schemas.contains_key("$") {
            continue;
        }
        let covered: BTreeSet<&str> = mapped
            .schemas
            .keys()
            .filter_map(|selector| top_level_key(selector))
            .collect();
        let keys: BTreeSet<&str> = fixture
            .as_object()
            .map(|object| object.keys().map(String::as_str).collect())
            .unwrap_or_default();
        for key in &keys {
            if !covered.contains(key) && !mapped.unchecked.contains_key(*key) {
                problems.push(format!(
                    "{name}: $.{key}: neither mapped to a schema nor listed as unchecked"
                ));
            }
        }
        for key in mapped.unchecked.keys() {
            if !keys.contains(key.as_str()) {
                problems.push(format!(
                    "{name}: $.{key}: listed as unchecked but not in the fixture"
                ));
            }
            if covered.contains(key.as_str()) {
                problems.push(format!("{name}: $.{key}: both mapped and unchecked"));
            }
        }
    }
    problems
}

fn top_level_key(selector: &str) -> Option<&str> {
    let rest = selector.strip_prefix("$.")?;
    Some(rest.split(['.', '[']).next().unwrap_or(rest))
}

/// The values a selector (`$`, `$.items[*]`, `$.user.tz_info`) picks out of a
/// fixture, each with its JSON path. A key the fixture lacks is an error, so a
/// mapping cannot go stale unnoticed.
fn select<'a>(fixture: &'a Value, selector: &str) -> Result<Vec<(String, &'a Value)>, String> {
    let Some(mut rest) = selector.strip_prefix('$') else {
        return Err("a selector starts with $".to_string());
    };
    let mut picked = vec![("$".to_string(), fixture)];
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("[*]") {
            rest = after;
            let mut next = Vec::new();
            for (path, value) in picked {
                let Some(items) = value.as_array() else {
                    return Err(format!("{path} is not an array"));
                };
                next.extend(
                    items
                        .iter()
                        .enumerate()
                        .map(|(index, item)| (format!("{path}[{index}]"), item)),
                );
            }
            picked = next;
        } else if let Some(after) = rest.strip_prefix('.') {
            let end = after.find(['.', '[']).unwrap_or(after.len());
            let key = &after[..end];
            rest = &after[end..];
            let mut next = Vec::new();
            for (path, value) in picked {
                let Some(field) = value.get(key) else {
                    return Err(format!("{path} has no field {key}"));
                };
                next.push((format!("{path}.{key}"), field));
            }
            picked = next;
        } else {
            return Err(format!("cannot read {rest}"));
        }
    }
    Ok(picked)
}

/// Every mismatch between the mapped fixtures and the spec, one line each:
/// `fixture: path: problem (schema)`, less the ones the mapping accepts.
fn spec_findings(
    spec: &Value,
    mapping: &Mapping,
    fixtures: &BTreeMap<String, Value>,
) -> Vec<String> {
    let mut findings = Vec::new();
    for (name, mapped) in &mapping.mapped {
        let Some(fixture) = fixtures.get(name) else {
            continue;
        };
        let mut used = BTreeSet::new();
        for (selector, schemas) in &mapped.schemas {
            let Ok(picked) = select(fixture, selector) else {
                continue;
            };
            let pointers = schemas.pointers();
            let schema = if let [pointer] = pointers.as_slice() {
                json!({ "$ref": pointer })
            } else {
                json!({ "anyOf": pointers.iter().map(|pointer| json!({ "$ref": pointer })).collect::<Vec<_>>() })
            };
            for (path, value) in picked {
                let mut found = Vec::new();
                Checker { spec }.check(&schema, value, &path, &mut found);
                for finding in found {
                    let pattern = wildcard(&finding.path);
                    if mapped.accepted.contains_key(&pattern) {
                        used.insert(pattern);
                        continue;
                    }
                    findings.push(format!(
                        "{name}: {}: {} ({})",
                        finding.path,
                        finding.problem,
                        pointers.join(" or ")
                    ));
                }
            }
        }
        for path in mapped.accepted.keys() {
            if !used.contains(path) {
                findings.push(format!(
                    "{name}: {path}: accepted in {MAP} but no longer a finding"
                ));
            }
        }
    }
    findings
}

/// A path with every array index written as `[*]`, as `accepted` keys it.
fn wildcard(path: &str) -> String {
    let mut out = String::new();
    let mut in_index = false;
    for c in path.chars() {
        match c {
            '[' => {
                in_index = true;
                out.push_str("[*]");
            }
            ']' => in_index = false,
            _ if in_index => {}
            _ => out.push(c),
        }
    }
    out
}

struct Finding {
    path: String,
    problem: String,
}

/// The part of JSON Schema (as OpenAPI 3.1 uses it) the mapped schemas use.
/// A keyword it does not know is a finding, so a spec that starts using one
/// is noticed rather than passed.
struct Checker<'a> {
    spec: &'a Value,
}

const ANNOTATIONS: &[&str] = &[
    "title",
    "description",
    "examples",
    "default",
    "format",
    "deprecated",
    "required",
];

impl Checker<'_> {
    fn check(&self, schema: &Value, value: &Value, path: &str, out: &mut Vec<Finding>) {
        let mut push = |problem: String| {
            out.push(Finding {
                path: path.to_string(),
                problem,
            })
        };
        let schema = match schema {
            Value::Bool(true) => return,
            Value::Bool(false) => return push("is not allowed here".to_string()),
            Value::Object(schema) => schema,
            _ => return push("has a schema that is not an object".to_string()),
        };
        for keyword in schema.keys() {
            let known = matches!(
                keyword.as_str(),
                "$ref"
                    | "anyOf"
                    | "type"
                    | "enum"
                    | "const"
                    | "properties"
                    | "additionalProperties"
                    | "items"
                    | "minimum"
                    | "maximum"
                    | "minLength"
                    | "maxLength"
            ) || ANNOTATIONS.contains(&keyword.as_str())
                || keyword.starts_with("x-");
            if !known {
                push(format!(
                    "schema uses {keyword}, which this check does not read"
                ));
            }
        }
        if let Some(pointer) = schema.get("$ref") {
            match pointer.as_str().and_then(|pointer| self.resolve(pointer)) {
                Some(target) => self.check(target, value, path, out),
                None => out.push(Finding {
                    path: path.to_string(),
                    problem: format!("schema {pointer} is not in the spec"),
                }),
            }
            return;
        }
        if let Some(branches) = schema.get("anyOf").and_then(Value::as_array) {
            self.check_any_of(branches, value, path, out);
            return;
        }
        if let Some(expected) = schema.get("type") {
            let allowed: Vec<&str> = match expected {
                Value::String(kind) => vec![kind.as_str()],
                Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            if !allowed.iter().any(|kind| is_kind(value, kind)) {
                return out.push(Finding {
                    path: path.to_string(),
                    problem: format!("is {}, expected {}", kind_of(value), allowed.join(" or ")),
                });
            }
        }
        if let Some(choices) = schema.get("enum").and_then(Value::as_array)
            && !choices.contains(value)
        {
            out.push(Finding {
                path: path.to_string(),
                problem: format!(
                    "is {value}, expected one of {}",
                    Value::from(choices.clone())
                ),
            });
        }
        if let Some(constant) = schema.get("const")
            && constant != value
        {
            out.push(Finding {
                path: path.to_string(),
                problem: format!("is {value}, expected {constant}"),
            });
        }
        if let Some(number) = value.as_f64() {
            if let Some(minimum) = schema.get("minimum").and_then(Value::as_f64)
                && number < minimum
            {
                out.push(Finding {
                    path: path.to_string(),
                    problem: format!("is {value}, below the minimum {minimum}"),
                });
            }
            if let Some(maximum) = schema.get("maximum").and_then(Value::as_f64)
                && number > maximum
            {
                out.push(Finding {
                    path: path.to_string(),
                    problem: format!("is {value}, above the maximum {maximum}"),
                });
            }
        }
        if let Some(text) = value.as_str() {
            let length = text.chars().count() as u64;
            if let Some(min) = schema.get("minLength").and_then(Value::as_u64)
                && length < min
            {
                out.push(Finding {
                    path: path.to_string(),
                    problem: format!("is shorter than {min} characters"),
                });
            }
            if let Some(max) = schema.get("maxLength").and_then(Value::as_u64)
                && length > max
            {
                out.push(Finding {
                    path: path.to_string(),
                    problem: format!("is longer than {max} characters"),
                });
            }
        }
        if let Some(object) = value.as_object() {
            let properties = schema.get("properties").and_then(Value::as_object);
            let additional = schema.get("additionalProperties");
            for (key, field) in object {
                let field_path = format!("{path}.{key}");
                match (
                    properties.and_then(|properties| properties.get(key)),
                    additional,
                ) {
                    (Some(field_schema), _) | (None, Some(field_schema)) => {
                        self.check(field_schema, field, &field_path, out);
                    }
                    (None, None) if properties.is_some() => out.push(Finding {
                        path: field_path,
                        problem: "is not a field the schema documents".to_string(),
                    }),
                    (None, None) => {}
                }
            }
        }
        if let (Some(items), Some(values)) = (schema.get("items"), value.as_array()) {
            for (index, item) in values.iter().enumerate() {
                self.check(items, item, &format!("{path}[{index}]"), out);
            }
        }
    }

    /// Passes when any branch does; otherwise reports the findings of the
    /// branch of the value's type with the fewest, or the types it could have.
    fn check_any_of(&self, branches: &[Value], value: &Value, path: &str, out: &mut Vec<Finding>) {
        let mut by_branch = Vec::new();
        for branch in branches {
            let mut found = Vec::new();
            self.check(branch, value, path, &mut found);
            if found.is_empty() {
                return;
            }
            by_branch.push((branch, found));
        }
        let kinds: Vec<Vec<String>> = branches.iter().map(|branch| self.kinds(branch)).collect();
        let fitting: Vec<usize> = kinds
            .iter()
            .enumerate()
            .filter(|(_, kinds)| kinds.iter().any(|kind| is_kind(value, kind)))
            .map(|(index, _)| index)
            .collect();
        if let Some(closest) = fitting
            .into_iter()
            .min_by_key(|index| by_branch[*index].1.len())
        {
            out.append(&mut by_branch.swap_remove(closest).1);
            return;
        }
        let mut expected: Vec<String> = kinds.into_iter().flatten().collect();
        expected.dedup();
        out.push(Finding {
            path: path.to_string(),
            problem: format!("is {}, expected {}", kind_of(value), expected.join(" or ")),
        });
    }

    /// The JSON types a schema admits at its top, following `$ref`.
    fn kinds(&self, schema: &Value) -> Vec<String> {
        if let Some(target) = schema
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|pointer| self.resolve(pointer))
        {
            return self.kinds(target);
        }
        if let Some(branches) = schema.get("anyOf").and_then(Value::as_array) {
            return branches
                .iter()
                .flat_map(|branch| self.kinds(branch))
                .collect();
        }
        match schema.get("type") {
            Some(Value::String(kind)) => vec![kind.clone()],
            Some(Value::Array(kinds)) => kinds
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        }
    }

    fn resolve(&self, pointer: &str) -> Option<&Value> {
        self.spec.pointer(pointer.strip_prefix('#')?)
    }
}

fn is_kind(value: &Value, kind: &str) -> bool {
    match kind {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "number" => value.is_number(),
        "integer" => {
            value.is_i64() || value.is_u64() || value.as_f64().is_some_and(|n| n.fract() == 0.0)
        }
        _ => false,
    }
}

fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) if is_kind(value, "integer") => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[test]
fn every_hypothetical_fixture_is_mapped_excluded_or_unmapped() {
    let problems = mapping_problems(&mapping(), &hypothetical_fixtures());

    assert!(problems.is_empty(), "\n{}\n", problems.join("\n"));
}

#[test]
fn the_hypothetical_fixtures_match_todoists_openapi_spec() {
    let Some(path) = std::env::var_os("TODOIST_OPENAPI") else {
        println!("skipped: set TODOIST_OPENAPI to the path of Todoist's openapi.json");
        return;
    };
    let text = std::fs::read_to_string(&path).expect("TODOIST_OPENAPI names a readable file");
    let spec: Value = serde_json::from_str(&text).expect("TODOIST_OPENAPI holds JSON");

    let findings = spec_findings(&spec, &mapping(), &hypothetical_fixtures());

    assert!(
        findings.is_empty(),
        "{} finding(s) against Todoist's OpenAPI spec:\n{}\n",
        findings.len(),
        findings.join("\n")
    );
}

fn tiny_spec() -> Value {
    json!({
        "components": { "schemas": {
            "Task": {
                "type": "object",
                "required": ["id", "content"],
                "properties": {
                    "id": { "type": "string" },
                    "priority": { "type": "integer", "minimum": 1, "maximum": 4 },
                    "parent_id": { "anyOf": [{ "type": "string" }, { "type": "null" }] },
                    "due": { "anyOf": [{ "type": "object", "additionalProperties": true }, { "type": "null" }] },
                    "labels": { "type": "array", "items": { "type": "string" } },
                    "kind": { "type": "string", "enum": ["absolute", "relative"] },
                    "duration": { "anyOf": [
                        { "type": "object", "additionalProperties": { "anyOf": [{ "type": "integer" }, { "type": "string" }] } },
                        { "type": "null" }
                    ] }
                }
            }
        } }
    })
}

fn tiny_mapping() -> Mapping {
    serde_json::from_value(json!({
        "mapped": {
            "HYPOTHETICAL_tasks.json": { "schemas": { "$.items[*]": "#/components/schemas/Task" } }
        },
        "excluded": {},
        "unmapped": {}
    }))
    .unwrap()
}

fn findings_for(fixture: Value) -> Vec<String> {
    let fixtures = BTreeMap::from([("HYPOTHETICAL_tasks.json".to_string(), fixture)]);
    spec_findings(&tiny_spec(), &tiny_mapping(), &fixtures)
}

#[test]
fn a_field_of_the_wrong_type_fails_naming_the_fixture_and_the_path() {
    let findings = findings_for(json!({
        "items": [
            { "id": "t1", "priority": 4 },
            { "id": "t2", "priority": "high" }
        ]
    }));

    assert_eq!(
        findings,
        [
            "HYPOTHETICAL_tasks.json: $.items[1].priority: is string, expected integer (#/components/schemas/Task)"
        ]
    );
}

#[test]
fn a_field_the_schema_does_not_document_is_a_finding() {
    let findings = findings_for(json!({ "items": [{ "id": "t1", "is_completed": true }] }));

    assert_eq!(
        findings,
        [
            "HYPOTHETICAL_tasks.json: $.items[0].is_completed: is not a field the schema documents (#/components/schemas/Task)"
        ]
    );
}

#[test]
fn nullable_fields_free_maps_and_missing_required_fields_pass() {
    let findings = findings_for(json!({
        "items": [{
            "id": "t1",
            "parent_id": null,
            "due": { "date": "2026-11-20", "anything": [1] },
            "labels": ["errands"],
            "kind": "relative",
            "duration": { "amount": 15, "unit": "minute" }
        }]
    }));

    assert_eq!(findings, Vec::<String>::new());
}

#[test]
fn a_nullable_field_reports_the_branch_its_value_fits() {
    let findings = findings_for(json!({
        "items": [{
            "id": "t1",
            "parent_id": 7,
            "duration": { "amount": 1.5 },
            "labels": ["a", 2],
            "kind": "location",
            "priority": 9
        }]
    }));

    assert_eq!(
        findings,
        [
            "HYPOTHETICAL_tasks.json: $.items[0].duration.amount: is number, expected integer or string (#/components/schemas/Task)",
            "HYPOTHETICAL_tasks.json: $.items[0].kind: is \"location\", expected one of [\"absolute\",\"relative\"] (#/components/schemas/Task)",
            "HYPOTHETICAL_tasks.json: $.items[0].labels[1]: is integer, expected string (#/components/schemas/Task)",
            "HYPOTHETICAL_tasks.json: $.items[0].parent_id: is integer, expected string or null (#/components/schemas/Task)",
            "HYPOTHETICAL_tasks.json: $.items[0].priority: is 9, above the maximum 4 (#/components/schemas/Task)",
        ]
    );
}

#[test]
fn an_accepted_finding_passes_and_a_stale_one_fails() {
    let mut mapping = tiny_mapping();
    let tasks = mapping.mapped.get_mut("HYPOTHETICAL_tasks.json").unwrap();
    tasks.accepted.insert(
        "$.items[*].is_completed".to_string(),
        "ratatoist reads it".to_string(),
    );
    tasks
        .accepted
        .insert("$.items[*].gone".to_string(), "no longer sent".to_string());
    let fixtures = BTreeMap::from([(
        "HYPOTHETICAL_tasks.json".to_string(),
        json!({ "items": [{ "id": "t1", "is_completed": true }] }),
    )]);

    let findings = spec_findings(&tiny_spec(), &mapping, &fixtures);

    assert_eq!(
        findings,
        [
            "HYPOTHETICAL_tasks.json: $.items[*].gone: accepted in openapi-map.json but no longer a finding"
        ]
    );
}

#[test]
fn a_fixture_in_no_list_or_a_stale_entry_is_a_mapping_problem() {
    let fixtures = BTreeMap::from([
        (
            "HYPOTHETICAL_tasks.json".to_string(),
            json!({ "items": [], "extra": 1 }),
        ),
        ("HYPOTHETICAL_new.json".to_string(), json!({})),
    ]);
    let mut mapping = tiny_mapping();
    mapping
        .excluded
        .insert("HYPOTHETICAL_gone.json".to_string(), "removed".to_string());

    let problems = mapping_problems(&mapping, &fixtures);

    assert_eq!(
        problems,
        [
            "HYPOTHETICAL_new.json: in none of mapped, excluded or unmapped in openapi-map.json",
            "HYPOTHETICAL_gone.json: listed in openapi-map.json but no such fixture",
            "HYPOTHETICAL_tasks.json: $.extra: neither mapped to a schema nor listed as unchecked",
        ]
    );
}
