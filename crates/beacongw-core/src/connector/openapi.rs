//! OpenAPI 3.x (JSON & YAML) importer for BeaconGW declarative REST connectors.
//!
//! Converts an OpenAPI 3.0 / 3.1 specification into a list of [`RestOperation`]s
//! with JSON Schema tool parameters, read-only / destructive annotations, and
//! resolved local `$ref` pointers.

use std::collections::{HashMap, HashSet};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::RestOperation;

/// Default cap on imported operations to prevent accidentally registering
/// thousands of tools from huge OpenAPI documents.
pub const DEFAULT_MAX_OPERATIONS: usize = 100;

/// Result of importing an OpenAPI 3.x specification.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenApiImportResult {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub base_url: String,
    pub operations: Vec<RestOperation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Parse an OpenAPI 3.x document (JSON or YAML) into [`OpenApiImportResult`].
pub fn parse_openapi_spec(
    raw: &str,
    base_url_override: Option<&str>,
    max_operations: Option<usize>,
) -> Result<OpenApiImportResult> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("OpenAPI specification cannot be empty");
    }

    let doc: Value = if trimmed.starts_with('{') {
        serde_json::from_str(trimmed).context("Invalid OpenAPI JSON specification")?
    } else {
        parse_yaml_to_json(trimmed).context("Invalid OpenAPI YAML specification")?
    };

    let root = doc
        .as_object()
        .context("OpenAPI specification root must be an object")?;

    let openapi_ver = root
        .get("openapi")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !openapi_ver.starts_with("3.") {
        if root.contains_key("swagger") {
            bail!("Swagger 2.0 is not directly supported; convert to OpenAPI 3.x first");
        }
        bail!("Missing or unsupported 'openapi' version (expected 3.x)");
    }

    let info = root.get("info").and_then(Value::as_object);
    let title = info
        .and_then(|i| i.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Imported REST API")
        .to_string();
    let description = info
        .and_then(|i| i.get("description"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let version = info
        .and_then(|i| i.get("version"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let mut warnings = Vec::new();
    let base_url = base_url_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            root.get("servers")
                .and_then(Value::as_array)
                .and_then(|servers| servers.first())
                .and_then(|s| s.get("url"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        })
        .context("OpenAPI spec has no 'servers[0].url'; pass base_url explicitly")?;

    let paths = root
        .get("paths")
        .and_then(Value::as_object)
        .context("OpenAPI spec is missing a 'paths' object")?;

    let limit = max_operations.unwrap_or(DEFAULT_MAX_OPERATIONS).max(1);
    let mut operations = Vec::new();
    let mut used_names: HashSet<String> = HashSet::new();

    const HTTP_METHODS: &[&str] = &["get", "post", "put", "patch", "delete"];

    'outer: for (path_template, path_item_raw) in paths {
        let path_item_val = resolve_ref(&doc, path_item_raw, &mut HashSet::new());
        let Some(path_item) = path_item_val.as_object() else {
            continue;
        };

        let shared_params = path_item
            .get("parameters")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        for &method_lc in HTTP_METHODS {
            let Some(op_raw) = path_item.get(method_lc) else {
                continue;
            };
            let op_val = resolve_ref(&doc, op_raw, &mut HashSet::new());
            let Some(op) = op_val.as_object() else {
                continue;
            };

            if operations.len() >= limit {
                warnings.push(format!(
                    "Truncated operations at limit ({limit}); increase max_operations to import more"
                ));
                break 'outer;
            }

            let raw_name = op
                .get("operationId")
                .and_then(Value::as_str)
                .map(sanitize_tool_name)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| fallback_tool_name(method_lc, path_template));
            let name = deduplicate_name(&raw_name, &mut used_names);

            let summary = op
                .get("summary")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let desc = op
                .get("description")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let description = match (summary, desc) {
                (Some(s), Some(d)) if s != d => format!("{s} — {d}"),
                (Some(s), _) => s.to_string(),
                (None, Some(d)) => d.to_string(),
                (None, None) => format!("{} {}", method_lc.to_uppercase(), path_template),
            };

            let input_schema = build_input_schema(&doc, &shared_params, op);
            let method = method_lc.to_uppercase();
            let read_only = method == "GET";
            let destructive = method == "DELETE";

            operations.push(RestOperation {
                name,
                description,
                method,
                path: path_template.clone(),
                input_schema,
                read_only,
                destructive,
            });
        }
    }

    if operations.is_empty() {
        bail!("OpenAPI spec contains no supported HTTP operations (GET/POST/PUT/PATCH/DELETE)");
    }

    Ok(OpenApiImportResult {
        title,
        description,
        version,
        base_url,
        operations,
        warnings,
    })
}

fn build_input_schema(doc: &Value, shared_params: &[Value], op: &Map<String, Value>) -> Value {
    let mut properties: Map<String, Value> = Map::new();
    let mut required: Vec<String> = Vec::new();
    let mut seen_required: HashSet<String> = HashSet::new();

    // Merge path-level and operation-level parameters (operation-level wins on name collision).
    let mut merged_params: Vec<Value> = Vec::new();
    let mut param_indices: HashMap<(String, String), usize> = HashMap::new();

    let op_params = op
        .get("parameters")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    for raw_param in shared_params.iter().chain(op_params.iter()) {
        let resolved = resolve_ref(doc, raw_param, &mut HashSet::new());
        let Some(obj) = resolved.as_object() else {
            continue;
        };
        let Some(name) = obj.get("name").and_then(Value::as_str) else {
            continue;
        };
        let location = obj
            .get("in")
            .and_then(Value::as_str)
            .unwrap_or("query")
            .to_string();
        let key = (location, name.to_string());
        if let Some(&idx) = param_indices.get(&key) {
            merged_params[idx] = resolved;
        } else {
            param_indices.insert(key, merged_params.len());
            merged_params.push(resolved);
        }
    }

    for param in merged_params {
        let Some(obj) = param.as_object() else {
            continue;
        };
        let location = obj.get("in").and_then(Value::as_str).unwrap_or("query");
        if location != "path" && location != "query" {
            continue;
        }
        let Some(name) = obj.get("name").and_then(Value::as_str) else {
            continue;
        };
        let mut prop_schema = obj
            .get("schema")
            .map(|s| resolve_schema(doc, s, &mut HashSet::new()))
            .unwrap_or_else(|| serde_json::json!({ "type": "string" }));
        if let Some(desc) = obj.get("description").and_then(Value::as_str) {
            if let Some(map) = prop_schema.as_object_mut() {
                map.entry("description".to_string())
                    .or_insert_with(|| Value::String(desc.to_string()));
            }
        }
        properties.insert(name.to_string(), prop_schema);

        let is_required = location == "path"
            || obj
                .get("required")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        if is_required && seen_required.insert(name.to_string()) {
            required.push(name.to_string());
        }
    }

    // Merge JSON request body schema.
    if let Some(rb_raw) = op.get("requestBody") {
        let rb = resolve_ref(doc, rb_raw, &mut HashSet::new());
        if let Some(rb_obj) = rb.as_object() {
            let body_required = rb_obj
                .get("required")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let json_schema = rb_obj
                .get("content")
                .and_then(Value::as_object)
                .and_then(|c| {
                    c.get("application/json")
                        .or_else(|| c.iter().find(|(k, _)| k.contains("json")).map(|(_, v)| v))
                })
                .and_then(|m| m.get("schema"))
                .map(|s| resolve_schema(doc, s, &mut HashSet::new()));

            if let Some(schema) = json_schema {
                let merged_into_top = if let Some(s_obj) = schema.as_object() {
                    if let Some(s_props) = s_obj.get("properties").and_then(Value::as_object) {
                        let has_collision = s_props.keys().any(|k| properties.contains_key(k));
                        if !has_collision {
                            for (k, v) in s_props {
                                properties.insert(k.clone(), v.clone());
                            }
                            if let Some(s_req) = s_obj.get("required").and_then(Value::as_array) {
                                for r in s_req.iter().filter_map(Value::as_str) {
                                    if seen_required.insert(r.to_string()) {
                                        required.push(r.to_string());
                                    }
                                }
                            }
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                };

                if !merged_into_top {
                    properties.insert("body".to_string(), schema);
                    if body_required && seen_required.insert("body".to_string()) {
                        required.push("body".to_string());
                    }
                }
            }
        }
    }

    let mut schema = Map::new();
    schema.insert("type".to_string(), Value::String("object".to_string()));
    schema.insert("properties".to_string(), Value::Object(properties));
    if !required.is_empty() {
        schema.insert(
            "required".to_string(),
            Value::Array(required.into_iter().map(Value::String).collect()),
        );
    }
    Value::Object(schema)
}

fn resolve_ref(doc: &Value, val: &Value, visited: &mut HashSet<String>) -> Value {
    let Some(ref_str) = val.get("$ref").and_then(Value::as_str) else {
        return val.clone();
    };
    if !ref_str.starts_with("#/") || !visited.insert(ref_str.to_string()) {
        return val.clone();
    }
    let pointer = &ref_str[1..];
    match doc.pointer(pointer) {
        Some(target) => resolve_ref(doc, target, visited),
        None => val.clone(),
    }
}

fn resolve_schema(doc: &Value, val: &Value, visited: &mut HashSet<String>) -> Value {
    let resolved = resolve_ref(doc, val, visited);
    match resolved {
        Value::Object(mut map) => {
            if let Some(props) = map.get_mut("properties").and_then(Value::as_object_mut) {
                let keys: Vec<String> = props.keys().cloned().collect();
                for k in keys {
                    if let Some(v) = props.get(&k).cloned() {
                        let mut branch = visited.clone();
                        props.insert(k, resolve_schema(doc, &v, &mut branch));
                    }
                }
            }
            if let Some(items) = map.get("items").cloned() {
                let mut branch = visited.clone();
                map.insert(
                    "items".to_string(),
                    resolve_schema(doc, &items, &mut branch),
                );
            }
            Value::Object(map)
        }
        other => other,
    }
}

fn sanitize_tool_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_underscore = false;
    for (idx, ch) in raw.chars().enumerate() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && idx > 0 && !prev_underscore && !out.ends_with('_') {
                // Convert camelCase boundary to snake_case.
                if out.chars().last().is_some_and(|c| c.is_ascii_lowercase()) {
                    out.push('_');
                }
            }
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    out.trim_matches('_').to_string()
}

fn fallback_tool_name(method: &str, path: &str) -> String {
    let segs: Vec<String> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let clean = s.trim_matches(|c| c == '{' || c == '}');
            sanitize_tool_name(clean)
        })
        .filter(|s| !s.is_empty())
        .collect();
    if segs.is_empty() {
        sanitize_tool_name(method)
    } else {
        format!("{}_{}", method.to_ascii_lowercase(), segs.join("_"))
    }
}

fn deduplicate_name(base: &str, used: &mut HashSet<String>) -> String {
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base}_{n}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

// ---------------------------------------------------------------------------
// Zero-dependency OpenAPI YAML -> serde_json::Value parser
// ---------------------------------------------------------------------------

struct YamlLine {
    indent: usize,
    text: String,
}

fn parse_yaml_to_json(input: &str) -> Result<Value> {
    let mut lines = Vec::new();
    for raw_line in input.lines() {
        let stripped = strip_yaml_comment(raw_line);
        let trimmed = stripped.trim();
        if trimmed.is_empty() || trimmed == "---" || trimmed == "..." {
            continue;
        }
        let indent = raw_line.chars().take_while(|c| *c == ' ').count();
        lines.push(YamlLine {
            indent,
            text: trimmed.to_string(),
        });
    }
    if lines.is_empty() {
        bail!("YAML document is empty");
    }
    let mut idx = 0;
    parse_yaml_block(&lines, &mut idx, lines[0].indent)
}

fn strip_yaml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_space = true;
    for (i, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double && prev_space => return &line[..i],
            _ => {}
        }
        prev_space = ch.is_whitespace();
    }
    line
}

fn parse_yaml_block(lines: &[YamlLine], idx: &mut usize, base_indent: usize) -> Result<Value> {
    if *idx >= lines.len() {
        return Ok(Value::Null);
    }
    if lines[*idx].text.starts_with("- ") || lines[*idx].text == "-" {
        parse_yaml_seq(lines, idx, base_indent)
    } else {
        parse_yaml_map(lines, idx, base_indent)
    }
}

fn parse_yaml_seq(lines: &[YamlLine], idx: &mut usize, base_indent: usize) -> Result<Value> {
    let mut arr = Vec::new();
    while *idx < lines.len() {
        let line = &lines[*idx];
        if line.indent < base_indent {
            break;
        }
        if line.indent != base_indent || !(line.text.starts_with("- ") || line.text == "-") {
            break;
        }
        let rest = line.text.strip_prefix('-').unwrap_or("").trim();
        *idx += 1;
        if rest.is_empty() {
            if *idx < lines.len() && lines[*idx].indent > base_indent {
                let child_indent = lines[*idx].indent;
                arr.push(parse_yaml_block(lines, idx, child_indent)?);
            } else {
                arr.push(Value::Null);
            }
        } else if let Some((k, v_str)) = split_yaml_key_value(rest) {
            // Inline mapping item starting on the `- key: val` line.
            let mut map = Map::new();
            let item_indent = base_indent + 2;
            let val = parse_yaml_value(lines, idx, v_str, item_indent)?;
            map.insert(unquote_yaml_scalar(k), val);
            while *idx < lines.len() && lines[*idx].indent >= item_indent {
                if lines[*idx].indent > item_indent {
                    break;
                }
                let next_text = lines[*idx].text.clone();
                if let Some((nk, nv)) = split_yaml_key_value(&next_text) {
                    *idx += 1;
                    let nval = parse_yaml_value(lines, idx, nv, item_indent)?;
                    map.insert(unquote_yaml_scalar(nk), nval);
                } else {
                    break;
                }
            }
            arr.push(Value::Object(map));
        } else {
            arr.push(parse_yaml_scalar(rest)?);
        }
    }
    Ok(Value::Array(arr))
}

fn parse_yaml_map(lines: &[YamlLine], idx: &mut usize, base_indent: usize) -> Result<Value> {
    let mut map = Map::new();
    while *idx < lines.len() {
        let line = &lines[*idx];
        if line.indent < base_indent {
            break;
        }
        if line.indent != base_indent {
            break;
        }
        let text = line.text.clone();
        let Some((k, v_str)) = split_yaml_key_value(&text) else {
            bail!("Expected YAML key: value pair near '{}'", text);
        };
        *idx += 1;
        let val = parse_yaml_value(lines, idx, v_str, base_indent)?;
        map.insert(unquote_yaml_scalar(k), val);
    }
    Ok(Value::Object(map))
}

fn parse_yaml_value(
    lines: &[YamlLine],
    idx: &mut usize,
    v_str: &str,
    parent_indent: usize,
) -> Result<Value> {
    let v = v_str.trim();
    if v.is_empty() {
        if *idx < lines.len() && lines[*idx].indent > parent_indent {
            let child_indent = lines[*idx].indent;
            parse_yaml_block(lines, idx, child_indent)
        } else {
            Ok(Value::Null)
        }
    } else if v == "|" || v == "|-" || v == ">" || v == ">-" {
        let folded = v.starts_with('>');
        let mut parts = Vec::new();
        while *idx < lines.len() && lines[*idx].indent > parent_indent {
            parts.push(lines[*idx].text.clone());
            *idx += 1;
        }
        let sep = if folded { " " } else { "\n" };
        Ok(Value::String(parts.join(sep)))
    } else {
        parse_yaml_scalar(v)
    }
}

fn split_yaml_key_value(s: &str) -> Option<(&str, &str)> {
    let mut in_single = false;
    let mut in_double = false;
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'\'' if !in_double => in_single = !in_single,
            b'"' if !in_single => in_double = !in_double,
            b':' if !in_single && !in_double => {
                if i + 1 == bytes.len() || bytes[i + 1].is_ascii_whitespace() {
                    let key = s[..i].trim();
                    let val = s[i + 1..].trim();
                    return Some((key, val));
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_yaml_scalar(s: &str) -> Result<Value> {
    let t = s.trim();
    if t.starts_with('{') || t.starts_with('[') {
        if let Ok(v) = serde_json::from_str::<Value>(t) {
            return Ok(v);
        }
        // Fallback for unquoted YAML flow arrays like `[a, b, c]`
        if t.starts_with('[') && t.ends_with(']') {
            let inner = t[1..t.len() - 1].trim();
            if inner.is_empty() {
                return Ok(Value::Array(Vec::new()));
            }
            let items: Result<Vec<Value>> = inner
                .split(',')
                .map(|part| parse_yaml_scalar(part.trim()))
                .collect();
            return Ok(Value::Array(items?));
        }
    }
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        return Ok(Value::String(unquote_yaml_scalar(t)));
    }
    match t {
        "null" | "~" => Ok(Value::Null),
        "true" => Ok(Value::Bool(true)),
        "false" => Ok(Value::Bool(false)),
        _ => {
            if let Ok(i) = t.parse::<i64>() {
                Ok(Value::Number(i.into()))
            } else if let Ok(f) = t.parse::<f64>() {
                Ok(serde_json::Number::from_f64(f)
                    .map(Value::Number)
                    .unwrap_or_else(|| Value::String(t.to_string())))
            } else {
                Ok(Value::String(t.to_string()))
            }
        }
    }
}

fn unquote_yaml_scalar(s: &str) -> String {
    let t = s.trim();
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        serde_json::from_str::<String>(t).unwrap_or_else(|_| t[1..t.len() - 1].to_string())
    } else if t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2 {
        t[1..t.len() - 1].replace("''", "'")
    } else {
        t.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openapi_json_with_refs_and_params() {
        let spec = r##"{
            "openapi": "3.0.3",
            "info": { "title": "Tasks API", "version": "1.0.0", "description": "Manage tasks" },
            "servers": [{ "url": "https://api.example.com/v1" }],
            "components": {
                "schemas": {
                    "CreateTask": {
                        "type": "object",
                        "required": ["title"],
                        "properties": {
                            "title": { "type": "string", "description": "Task title" },
                            "priority": { "type": "integer" }
                        }
                    }
                }
            },
            "paths": {
                "/tasks": {
                    "get": {
                        "operationId": "listTasks",
                        "summary": "List all tasks",
                        "parameters": [
                            { "name": "status", "in": "query", "schema": { "type": "string" } }
                        ]
                    },
                    "post": {
                        "operationId": "createTask",
                        "summary": "Create a task",
                        "requestBody": {
                            "required": true,
                            "content": {
                                "application/json": {
                                    "schema": { "$ref": "#/components/schemas/CreateTask" }
                                }
                            }
                        }
                    }
                },
                "/tasks/{id}": {
                    "parameters": [
                        { "name": "id", "in": "path", "required": true, "schema": { "type": "string" } }
                    ],
                    "delete": {
                        "operationId": "deleteTask",
                        "summary": "Delete a task"
                    }
                }
            }
        }"##;

        let res = parse_openapi_spec(spec, None, None).expect("parse json spec");
        assert_eq!(res.title, "Tasks API");
        assert_eq!(res.base_url, "https://api.example.com/v1");
        assert_eq!(res.operations.len(), 3);

        let list = res
            .operations
            .iter()
            .find(|o| o.name == "list_tasks")
            .unwrap();
        assert_eq!(list.method, "GET");
        assert!(list.read_only);
        assert!(!list.destructive);
        assert!(list.input_schema["properties"]["status"].is_object());

        let create = res
            .operations
            .iter()
            .find(|o| o.name == "create_task")
            .unwrap();
        assert_eq!(create.method, "POST");
        assert!(!create.read_only);
        assert_eq!(create.input_schema["properties"]["title"]["type"], "string");
        assert_eq!(create.input_schema["required"][0], "title");

        let del = res
            .operations
            .iter()
            .find(|o| o.name == "delete_task")
            .unwrap();
        assert_eq!(del.method, "DELETE");
        assert!(del.destructive);
        assert_eq!(del.input_schema["required"][0], "id");
    }

    #[test]
    fn parses_openapi_yaml_spec() {
        let yaml = r#"
openapi: 3.1.0
info:
  title: Notes YAML API
  version: "2.0"
servers:
  - url: https://notes.example.com/api
paths:
  /notes/{note_id}:
    get:
      operationId: getNote
      summary: Fetch a note by ID
      parameters:
        - name: note_id
          in: path
          required: true
          schema:
            type: string
        - name: include_tags
          in: query
          schema:
            type: boolean
"#;
        let res = parse_openapi_spec(yaml, None, None).expect("parse yaml spec");
        assert_eq!(res.title, "Notes YAML API");
        assert_eq!(res.base_url, "https://notes.example.com/api");
        assert_eq!(res.operations.len(), 1);
        let op = &res.operations[0];
        assert_eq!(op.name, "get_note");
        assert_eq!(op.method, "GET");
        assert!(op.read_only);
        assert_eq!(op.input_schema["properties"]["note_id"]["type"], "string");
        assert_eq!(
            op.input_schema["properties"]["include_tags"]["type"],
            "boolean"
        );
    }

    #[test]
    fn rejects_swagger_v2_and_empty_specs() {
        assert!(parse_openapi_spec("", None, None).is_err());
        assert!(parse_openapi_spec(r#"{"swagger":"2.0"}"#, None, None).is_err());
    }
}
