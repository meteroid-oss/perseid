//! Arazzo 1.0 workflows, compiled into tests each SDK runs against a live server.
//!
//! Only a subset is supported, checked against the spec: anything else fails generation with
//! the workflow and step it is in. The model [`compile`] returns is the same for every language.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail, ensure};
use heck::ToShoutySnakeCase as _;
use serde_json::{Map, Value, json};

use crate::{
    api::{Api, security::SchemeKind},
    spec,
};

/// An Arazzo document, as read from the file `path` names relative to perseid.toml.
#[derive(Debug)]
pub(crate) struct Document {
    pub(crate) path: String,
    dir: PathBuf,
    value: Value,
}

impl Document {
    pub(crate) fn parse(path: &str, dir: &Path, text: &str) -> Result<Self> {
        let value = match text.trim_start().starts_with('{') {
            true => serde_json::from_str(text).map_err(anyhow::Error::from),
            false => serde_norway::from_str::<Value>(text).map_err(anyhow::Error::from),
        }
        .with_context(|| format!("parsing {path}"))?;
        Ok(Document {
            path: path.to_owned(),
            dir: dir.to_owned(),
            value,
        })
    }
}

/// The documents `patterns` name, relative to `root`. A `*` in a file name matches any text.
pub(crate) fn load(patterns: &[String], root: &Path) -> Result<Vec<Document>> {
    let mut paths = BTreeSet::new();
    for pattern in patterns {
        let (dir, name) = match pattern.rsplit_once('/') {
            Some((dir, name)) => (dir, name),
            None => ("", pattern.as_str()),
        };
        ensure!(
            !dir.contains('*'),
            "`workflows`: `{pattern}` has a `*` in a folder name, only file names may"
        );
        let found: Vec<String> = match name.contains('*') {
            false => vec![pattern.clone()]
                .into_iter()
                .filter(|p| root.join(p).is_file())
                .collect(),
            true => std::fs::read_dir(root.join(dir))
                .into_iter()
                .flatten()
                .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .filter(|file| wildcard(name, file))
                .map(|file| match dir {
                    "" => file,
                    dir => format!("{dir}/{file}"),
                })
                .collect(),
        };
        ensure!(
            !found.is_empty(),
            "`workflows`: no file matches `{pattern}`"
        );
        paths.extend(found);
    }
    paths
        .into_iter()
        .map(|path| {
            let file = root.join(&path);
            let text = std::fs::read_to_string(&file).with_context(|| format!("reading {path}"))?;
            Document::parse(&path, file.parent().unwrap_or(root), &text)
        })
        .collect()
}

fn wildcard(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((head, tail)) => {
            text.starts_with(head)
                && (head.len()..=text.len())
                    .any(|i| text.is_char_boundary(i) && wildcard(tail, &text[i..]))
        }
    }
}

/// The spec the SDK is generated from.
pub(crate) struct Spec<'a> {
    /// Where perseid.toml's `spec` points: a path relative to `root`, or a URL.
    pub(crate) location: &'a str,
    pub(crate) root: &'a Path,
    /// The spec, as JSON.
    pub(crate) value: &'a Value,
    /// The SDK's API model, without the operations it leaves out.
    pub(crate) api: &'a Api,
}

/// The workflows of `documents`, as templates render them:
///
/// - `{id, file, summary, inputs, steps, outputs}` for each;
/// - an input is `{name, value}`, or `{name, unique: true}` for a string made unique at runtime;
/// - a step is `{id, sdk}` or `{id, http}`, with `success`, `retry` and `outputs`;
/// - values are JSON in which `{"$expr": "inputs.x"}` and `{"$expr": "steps.s.outputs.o"}` stand
///   for the value of an expression, `{"$concat": [...]}` for text interpolating some.
pub(crate) fn compile(documents: &[Document], spec: &Spec) -> Result<Value> {
    let mut workflows = Vec::new();
    let mut errors = Vec::new();
    let mut ids = BTreeMap::new();
    for doc in documents {
        let mut sources = Sources::new(doc, spec)?;
        for workflow in array(&doc.value["workflows"]) {
            let id = workflow["workflowId"].as_str().unwrap_or_default();
            let at = At {
                file: &doc.path,
                workflow: id,
                step: None,
            };
            ensure!(
                !id.is_empty(),
                "{}: a workflow has no `workflowId`",
                doc.path
            );
            if let Some(other) = ids.insert(id.to_owned(), doc.path.clone()) {
                bail!("{at}: `{id}` is also the id of a workflow of {other}");
            }
            match self::workflow(workflow, &mut sources, spec, &at) {
                Ok(workflow) => workflows.push(workflow),
                Err(error) => errors.push(format!("{error:#}")),
            }
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    let http = workflows
        .iter()
        .flat_map(|w| array(&w["steps"]))
        .any(|s| s.get("http").is_some());
    let auth = match http {
        true => http_auth(spec.api)?,
        false => Value::Null,
    };
    Ok(json!({ "workflows": workflows, "http_auth": auth }))
}

/// Where an error is: the file, workflow and step.
struct At<'a> {
    file: &'a str,
    workflow: &'a str,
    step: Option<&'a str>,
}

impl std::fmt::Display for At<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: workflow `{}`", self.file, self.workflow)?;
        match self.step {
            Some(step) => write!(f, ", step `{step}`"),
            None => Ok(()),
        }
    }
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// Fails on the keys of `value` beyond `known`, which the supported subset leaves out.
fn only(value: &Value, known: &[&str], what: &str, at: &At) -> Result<()> {
    for key in value.as_object().into_iter().flatten().map(|(k, _)| k) {
        ensure!(
            known.contains(&key.as_str()) || key.starts_with("x-"),
            "{at}: `{key}` of {what} is not supported in workflows"
        );
    }
    Ok(())
}

/// The source descriptions of a document: the spec's, and the others' documents once read.
struct Sources<'a> {
    own: String,
    others: BTreeMap<String, (String, Option<Value>)>,
    doc: &'a Document,
}

impl<'a> Sources<'a> {
    fn new(doc: &'a Document, spec: &Spec) -> Result<Self> {
        let version = doc.value["arazzo"].as_str().unwrap_or_default();
        ensure!(
            version.starts_with("1.0."),
            "{}: `arazzo` is {:?}, perseid reads Arazzo 1.0",
            doc.path,
            doc.value["arazzo"]
        );
        let mut sources = BTreeMap::new();
        for source in array(&doc.value["sourceDescriptions"]) {
            let name = source["name"].as_str().unwrap_or_default();
            let url = source["url"].as_str().unwrap_or_default();
            ensure!(
                source["type"].as_str().unwrap_or("openapi") == "openapi",
                "{}: source description `{name}` is not of type `openapi`, workflows only call OpenAPI operations",
                doc.path
            );
            ensure!(
                !name.is_empty() && !url.is_empty(),
                "{}: a source description lacks a `name` or `url`",
                doc.path
            );
            sources.insert(name.to_owned(), resolve(url, &doc.dir));
        }
        ensure!(!sources.is_empty(), "{}: no `sourceDescriptions`", doc.path);
        let target = resolve(spec.location, spec.root);
        let same: Vec<&String> = (sources.iter())
            .filter(|(_, url)| same_location(url, &target))
            .map(|(name, _)| name)
            .collect();
        let own = match (same.as_slice(), sources.len()) {
            ([name], _) => (*name).clone(),
            ([], 1) => sources.keys().next().unwrap().clone(),
            _ => bail!(
                "{}: no single source description is the spec ({}): point the `url` of one at it",
                doc.path,
                spec.location
            ),
        };
        let others = (sources.into_iter())
            .filter(|(name, _)| *name != own)
            .map(|(name, url)| (name, (url, None)))
            .collect();
        Ok(Sources { own, others, doc })
    }

    /// The document of the source `name`, read on first use.
    fn document(&mut self, name: &str) -> Result<&Value> {
        let (url, doc) = self.others.get_mut(name).context("unknown source")?;
        if doc.is_none() {
            let value = spec::load(url, Path::new(".")).with_context(|| {
                format!("{}: reading source description `{name}`", self.doc.path)
            })?;
            *doc = Some(value);
        }
        Ok(doc.as_ref().unwrap())
    }
}

/// `url` as a URL, or as a path relative to `dir`.
fn resolve(url: &str, dir: &Path) -> String {
    match url.starts_with("http://") || url.starts_with("https://") {
        true => url.to_owned(),
        false => dir.join(url).to_string_lossy().into_owned(),
    }
}

fn same_location(a: &str, b: &str) -> bool {
    let canonical = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p));
    a == b || canonical(a) == canonical(b)
}

/// The names expressions can read, as they are written after `$`.
#[derive(Default)]
struct Scope {
    inputs: BTreeSet<String>,
    /// The outputs of the steps run so far, by step.
    outputs: BTreeMap<String, BTreeSet<String>>,
}

fn workflow(workflow: &Value, sources: &mut Sources, spec: &Spec, at: &At) -> Result<Value> {
    only(
        workflow,
        &[
            "workflowId",
            "summary",
            "description",
            "inputs",
            "steps",
            "outputs",
        ],
        "a workflow",
        at,
    )?;
    let mut scope = Scope::default();
    let inputs = inputs(&workflow["inputs"], &sources.doc.value, at)?;
    scope.inputs = (inputs.iter())
        .filter_map(|i| i["name"].as_str().map(str::to_owned))
        .collect();
    let mut steps = Vec::new();
    for step in array(&workflow["steps"]) {
        let id = step["stepId"].as_str().unwrap_or_default();
        ensure!(!id.is_empty(), "{at}: a step has no `stepId`");
        ensure!(
            !scope.outputs.contains_key(id),
            "{at}: two steps are named `{id}`"
        );
        let at = At {
            step: Some(id),
            ..*at
        };
        let compiled = self::step(step, sources, spec, &scope, &at)?;
        let outputs = (array(&compiled["outputs"]).iter())
            .filter_map(|o| o["name"].as_str().map(str::to_owned))
            .collect();
        scope.outputs.insert(id.to_owned(), outputs);
        steps.push(compiled);
    }
    ensure!(!steps.is_empty(), "{at}: no `steps`");
    let mut outputs = Vec::new();
    for (name, expression) in workflow["outputs"].as_object().into_iter().flatten() {
        let value = template(expression, &scope, at)?;
        outputs.push(json!({ "name": name, "value": value }));
    }
    // Inputs no expression reads need no value.
    let used = used_inputs(&steps);
    let inputs: Vec<Value> = (inputs.into_iter())
        .filter(|i| used.contains(i["name"].as_str().unwrap_or_default()))
        .collect();
    Ok(json!({
        "id": at.workflow,
        "file": at.file,
        "summary": workflow["summary"].as_str().map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")),
        "inputs": inputs,
        "steps": steps,
        "outputs": outputs,
    }))
}

/// The properties of the `inputs` schema, inline or in the `components.inputs` of `doc`, each
/// with the value a test gives it.
fn inputs(schema: &Value, doc: &Value, at: &At) -> Result<Vec<Value>> {
    if schema.is_null() {
        return Ok(vec![]);
    }
    let schema = match schema.get("$ref") {
        None => schema,
        Some(reference) => {
            let name = (reference.as_str())
                .and_then(|r| r.strip_prefix("#/components/inputs/"))
                .with_context(|| {
                    format!("{at}: `inputs` is {reference}, not a `#/components/inputs/<name>`")
                })?;
            let found = &doc["components"]["inputs"][name];
            ensure!(!found.is_null(), "{at}: no `components.inputs.{name}`");
            found
        }
    };
    let mut inputs = Vec::new();
    for (name, property) in schema["properties"].as_object().into_iter().flatten() {
        let example =
            (property.get("examples").and_then(|e| e.get(0))).or_else(|| property.get("example"));
        let input = match property.get("default").or(example) {
            Some(value) => json!({ "name": name, "value": value }),
            None if property["type"].as_str().unwrap_or("string") == "string"
                && property.get("format").is_none()
                && property.get("enum").is_none() =>
            {
                json!({ "name": name, "unique": true })
            }
            // Read from `<ENV_PREFIX>_TEST_INPUT_<ENV>`: as is when text, else as JSON.
            None => json!({
                "name": name,
                "env": name.to_shouty_snake_case(),
                "text": property["type"].as_str().unwrap_or("string") == "string",
            }),
        };
        inputs.push(input);
    }
    Ok(inputs)
}

fn used_inputs(steps: &[Value]) -> BTreeSet<String> {
    fn walk(value: &Value, out: &mut BTreeSet<String>) {
        match value {
            Value::Object(map) => {
                if let Some(name) = map
                    .get("$expr")
                    .and_then(Value::as_str)
                    .and_then(|e| e.strip_prefix("inputs."))
                {
                    out.insert(name.to_owned());
                }
                map.values().for_each(|v| walk(v, out));
            }
            Value::Array(items) => items.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    steps.iter().for_each(|s| walk(s, &mut out));
    out
}

fn step(step: &Value, sources: &mut Sources, spec: &Spec, scope: &Scope, at: &At) -> Result<Value> {
    only(
        step,
        &[
            "stepId",
            "description",
            "operationId",
            "operationPath",
            "workflowId",
            "parameters",
            "requestBody",
            "successCriteria",
            "onSuccess",
            "onFailure",
            "outputs",
        ],
        "a step",
        at,
    )?;
    ensure!(
        step.get("operationPath").is_none() && step.get("workflowId").is_none(),
        "{at}: steps call an operation by `operationId`, not `operationPath` or `workflowId`"
    );
    ensure!(
        array(&step["onSuccess"]).is_empty(),
        "{at}: `onSuccess` actions are not supported in workflows, steps run in order"
    );
    let operation = step["operationId"]
        .as_str()
        .with_context(|| format!("{at}: no `operationId`"))?;
    let params = parameters(step, scope, at)?;
    let body = match &step["requestBody"] {
        Value::Null => None,
        body => {
            only(body, &["contentType", "payload"], "a request body", at)?;
            let content_type = body["contentType"].as_str().unwrap_or("application/json");
            ensure!(
                is_json(content_type),
                "{at}: the request body is `{content_type}`, workflows send JSON bodies only"
            );
            Some(template(&body["payload"], scope, at)?)
        }
    };
    let (source, id) = match operation.strip_prefix("$sourceDescriptions.") {
        Some(qualified) => {
            let (source, id) = qualified
                .split_once('.')
                .with_context(|| format!("{at}: `{operation}` names no operation"))?;
            ensure!(
                source == sources.own || sources.others.contains_key(source),
                "{at}: `{operation}`: no source description is named `{source}`"
            );
            (source.to_owned(), id)
        }
        None => (own_or_other(operation, sources, spec, at)?, operation),
    };
    let in_sdk = (spec.api.resources.values())
        .any(|resource| resource.operations.iter().any(|op| op.id == id));
    let mut compiled = match (source == sources.own, in_sdk) {
        (true, true) => json!({ "sdk": sdk_call(id, params, body, spec, at)? }),
        (true, false) => json!({ "http": http_call(spec.value, id, params, body, at)? }),
        (false, _) => {
            json!({ "http": http_call(sources.document(&source)?, id, params, body, at)? })
        }
    };
    // The types of the JSON bodies the operation answers with: success, then errors.
    let bodies =
        (compiled.get_mut("sdk")).and_then(|sdk| sdk["response"].as_object_mut()?.remove("bodies"));
    let types = serde_json::to_value(&spec.api.types)?;
    let json_body = |what: &str, pointer: &str| -> Result<()> {
        let Some(bodies) = &bodies else {
            return Ok(());
        };
        ensure!(
            !array(bodies).is_empty(),
            "{at}: {what} reads the response body, which `{id}` does not answer with JSON"
        );
        let tokens: Vec<String> = (pointer.split('/').skip(1))
            .map(|t| t.replace("~1", "/").replace("~0", "~"))
            .collect();
        let reasons: Vec<String> = (array(bodies).iter())
            .filter_map(|ty| walk(&types, ty, &tokens, "").err())
            .collect();
        match reasons.first() {
            Some(reason) if reasons.len() == array(bodies).len() => {
                bail!("{at}: {what} reads `{pointer}`, which no response of `{id}` has: {reason}")
            }
            _ => Ok(()),
        }
    };
    let mut success = Vec::new();
    for criterion in array(&step["successCriteria"]) {
        let criterion = self::criterion(criterion, scope, at)?;
        for clause in array(&criterion["any"]).iter().flat_map(array) {
            if clause["subject"] == "body" {
                let pointer = clause["pointer"].as_str().unwrap_or_default();
                json_body("a success criterion", pointer)?;
            }
        }
        success.push(criterion);
    }
    let mut outputs = Vec::new();
    for (name, expression) in step["outputs"].as_object().into_iter().flatten() {
        let source = expression.as_str().unwrap_or_default();
        let output = match (source, header_name(source)) {
            ("$statusCode", _) => json!({ "name": name, "subject": "status" }),
            (_, Some(header)) => json!({ "name": name, "subject": "header", "header": header }),
            _ => match body_pointer(source) {
                Some(pointer) => {
                    json_body(&format!("output `{name}`"), &pointer)?;
                    json!({ "name": name, "subject": "body", "pointer": pointer })
                }
                None => bail!(
                    "{at}: output `{name}` is {expression}: outputs are `$statusCode`, `$response.body#/<json-pointer>` or `$response.header.<name>`"
                ),
            },
        };
        outputs.push(output);
    }
    let map = compiled.as_object_mut().unwrap();
    map.insert("id".into(), at.step.into());
    map.insert("success".into(), success.into());
    map.insert("retry".into(), retry(&step["onFailure"], at)?);
    map.insert("outputs".into(), outputs.into());
    Ok(compiled)
}

/// The source of an unqualified `operationId`: the spec's when the spec has it.
fn own_or_other(id: &str, sources: &mut Sources, spec: &Spec, at: &At) -> Result<String> {
    if operation_in(spec.value, id).is_some() {
        return Ok(sources.own.clone());
    }
    let names: Vec<String> = sources.others.keys().cloned().collect();
    let mut found = Vec::new();
    for name in names {
        if operation_in(sources.document(&name)?, id).is_some() {
            found.push(name);
        }
    }
    match found.as_slice() {
        [name] => Ok(name.clone()),
        [] => bail!("{at}: no operation `{id}` in the spec or the other source descriptions"),
        _ => bail!(
            "{at}: `{id}` is in several source descriptions ({}): write `$sourceDescriptions.<name>.{id}`",
            found.join(", ")
        ),
    }
}

/// `(path, method, operation)` of the operation `id` of an OpenAPI document.
fn operation_in<'a>(doc: &'a Value, id: &str) -> Option<(&'a str, &'a str, &'a Value)> {
    let paths = doc["paths"].as_object()?;
    paths.iter().find_map(|(path, item)| {
        item.as_object()?
            .iter()
            .find(|(_, op)| op["operationId"] == id)
            .map(|(method, op)| (path.as_str(), method.as_str(), op))
    })
}

fn is_json(content_type: &str) -> bool {
    let essence = content_type.split(';').next().unwrap_or_default().trim();
    essence == "application/json" || essence.ends_with("+json")
}

/// A step parameter: where it goes, its name and its value.
struct Param {
    location: String,
    name: String,
    value: Value,
}

fn parameters(step: &Value, scope: &Scope, at: &At) -> Result<Vec<Param>> {
    let mut params = Vec::new();
    for param in array(&step["parameters"]) {
        ensure!(
            param.get("reference").is_none(),
            "{at}: parameters given by `reference` are not supported in workflows"
        );
        only(param, &["name", "in", "value"], "a parameter", at)?;
        let name = param["name"].as_str().unwrap_or_default();
        let location = param["in"].as_str().unwrap_or_default();
        ensure!(
            matches!(location, "path" | "query" | "header"),
            "{at}: parameter `{name}` is `in: {location:?}`, workflows send `path`, `query` and `header` parameters"
        );
        ensure!(
            !params
                .iter()
                .any(|p: &Param| p.name == name && p.location == location),
            "{at}: parameter `{name}` is given twice"
        );
        params.push(Param {
            location: location.to_owned(),
            name: name.to_owned(),
            value: template(&param["value"], scope, at)?,
        });
    }
    Ok(params)
}

/// A call of the SDK's method for the operation `id`.
fn sdk_call(
    id: &str,
    params: Vec<Param>,
    body: Option<Value>,
    spec: &Spec,
    at: &At,
) -> Result<Value> {
    let found = spec.api.resources.values().find_map(|resource| {
        let index = (resource.operations.iter()).position(|op| op.id == id && !op.stream)?;
        Some((resource, index))
    });
    let (resource, index) = found.with_context(|| format!("{at}: `{id}` is not in the SDK"))?;
    let op = serde_json::to_value(&resource.operations[index])?;
    let types = serde_json::to_value(&spec.api.types)?;
    ensure!(
        op["response_is_event_stream"] != true,
        "{at}: `{id}` answers with an event stream, which workflows do not read"
    );
    let mut path_args = Vec::new();
    let mut query_args = Vec::new();
    let mut header_args = Vec::new();
    for param in &params {
        let (list, key) = match param.location.as_str() {
            "path" => ("typed_path_params", "name"),
            "query" => ("query_params", "name"),
            _ => ("header_params", "name"),
        };
        let declared = array(&op[list])
            .iter()
            .find(|p| p[key] == param.name.as_str() && p["cookie"] != true)
            .with_context(|| {
                format!(
                    "{at}: `{id}` has no {} parameter `{}`",
                    param.location, param.name
                )
            })?;
        let what = format!("parameter `{}`", param.name);
        let kind = param_kind(&types, &declared["type"]).with_context(|| {
            format!("{at}: {what} of `{id}` is of a type workflows do not send")
        })?;
        check_literal(&param.value, &kind, &types, &what, at)?;
        let mut arg = json!({ "name": param.name, "value": param.value });
        arg.as_object_mut()
            .unwrap()
            .extend(kind.as_object().cloned().unwrap_or_default());
        for key in ["ident", "required"] {
            if let Some(value) = declared.get(key) {
                arg[key] = value.clone();
            }
        }
        match param.location.as_str() {
            "path" => path_args.push(arg),
            "query" => query_args.push(arg),
            _ => header_args.push(arg),
        }
    }
    for declared in array(&op["typed_path_params"]) {
        let name = declared["name"].as_str().unwrap_or_default();
        ensure!(
            path_args.iter().any(|a| a["name"] == name),
            "{at}: `{id}` needs the path parameter `{name}`"
        );
    }
    for (list, location) in [("query_params", "query"), ("header_params", "header")] {
        for declared in array(&op[list]).iter().filter(|p| p["required"] == true) {
            let name = declared["name"].as_str().unwrap_or_default();
            let given = (params.iter()).any(|p| p.name == name && p.location == location);
            ensure!(
                given,
                "{at}: `{id}` needs the {location} parameter `{name}`"
            );
        }
    }
    // Path arguments in the order the method takes them.
    let order =
        |a: &Value| (array(&op["typed_path_params"]).iter()).position(|p| p["name"] == a["name"]);
    path_args.sort_by_key(order);
    let body = match (body, op["request_body_kind"].as_str().unwrap_or_default()) {
        (None, "none") => Value::Null,
        (None, _) if op["request_body_optional"] == true => Value::Null,
        (None, _) => bail!("{at}: `{id}` needs a `requestBody`"),
        (Some(_), "none") => bail!("{at}: `{id}` takes no request body"),
        (Some(value), "json" | "form") => {
            let schema = op["request_body_schema_name"].as_str();
            match schema.filter(|_| op["request_body_is_list"] != true) {
                Some(schema) => json!({ "schema": schema, "value": value }),
                None => bail!(
                    "{at}: the body of `{id}` is not a named object schema, which workflows only send"
                ),
            }
        }
        (Some(_), kind) => bail!("{at}: `{id}` takes a {kind} body, workflows send JSON"),
    };
    let response = if let Some(schema) = op["response_body_schema_name"].as_str() {
        let kind = match op["response_body_is_list"] == true {
            true => "list",
            false => "model",
        };
        json!({ "kind": kind, "schema": schema })
    } else if op["response_body_json_type"].is_object() {
        json!({ "kind": "json", "schemas": schema_refs(&op["response_body_json_type"]) })
    } else if op["response_is_binary"] == true || op["response_is_text"] == true {
        json!({ "kind": "opaque" })
    } else {
        json!({ "kind": "none" })
    };
    let mut response = response;
    response["paginated"] = op["pagination"].is_object().into();
    let mut bodies = Vec::new();
    match response["kind"].as_str() {
        Some("model") => bodies.push(json!({ "id": "SchemaRef", "name": response["schema"] })),
        Some("list") => bodies.push(json!({ "id": "List",
            "inner": { "id": "SchemaRef", "name": response["schema"] } })),
        Some("json") => bodies.push(op["response_body_json_type"].clone()),
        _ => {}
    }
    for schema in op["errors"]
        .as_object()
        .into_iter()
        .flat_map(|e| e.values())
    {
        bodies.push(json!({ "id": "SchemaRef", "name": schema }));
    }
    response["bodies"] = bodies.into();
    Ok(json!({
        "operation_id": id,
        "resource": resource.name,
        "resource_path": resource.path,
        "index": index,
        "path_args": path_args,
        "query_args": query_args,
        "header_args": header_args,
        "body": body,
        "response": response,
    }))
}

/// The schemas the type `ty` names, through lists, maps, nullables and union variants.
fn schema_refs(ty: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    match ty["id"].as_str().unwrap_or_default() {
        "SchemaRef" => out.push(ty["name"].clone()),
        "List" | "Set" | "Nullable" => out.extend(schema_refs(&ty["inner"])),
        "Map" => out.extend(schema_refs(&ty["value_ty"])),
        "Union" => {
            (array(&ty["variants"]).iter()).for_each(|v| out.extend(schema_refs(&v["type"])))
        }
        _ => {}
    }
    out
}

/// Fails unless the JSON pointer `tokens` can point into a value of type `ty`, `at` being the
/// pointer to it.
fn walk(types: &Value, ty: &Value, tokens: &[String], at: &str) -> Result<(), String> {
    let Some((token, rest)) = tokens.split_first() else {
        return Ok(());
    };
    let next = format!("{at}/{token}");
    match ty["id"].as_str().unwrap_or_default() {
        // `length`, as Redocly Respect reads it: the number of items.
        "List" | "Set" if token == "length" && rest.is_empty() => Ok(()),
        "List" | "Set" => match token.parse::<usize>() {
            Ok(_) => walk(types, &ty["inner"], rest, &next),
            Err(_) => Err(format!(
                "`{at}` is a list, and `{token}` no index nor `length`"
            )),
        },
        "Map" => walk(types, &ty["value_ty"], rest, &next),
        "Nullable" => walk(types, &ty["inner"], rest, at),
        "SchemaRef" => {
            let name = ty["name"].as_str().unwrap_or_default();
            let schema = &types[name];
            match schema["kind"].as_str().unwrap_or_default() {
                "struct" => {
                    let field = array(&schema["fields"])
                        .iter()
                        .find(|f| f["name"] == token.as_str());
                    match (field, &schema["additional_properties"]) {
                        (Some(field), _) => walk(types, &field["type"], rest, &next),
                        (None, extra) if extra.is_object() => walk(types, extra, rest, &next),
                        // `allOf` bases are flattened fields: the property may be one of theirs.
                        (None, _)
                            if array(&schema["fields"]).iter().any(|f| {
                                f["flatten"] == true && walk(types, &f["type"], tokens, at).is_ok()
                            }) =>
                        {
                            Ok(())
                        }
                        (None, _) => Err(format!("`{at}` ({name}) has no property `{token}`")),
                    }
                }
                "alias" => walk(types, &schema["target"], tokens, at),
                "struct_enum" => Ok(()),
                _ => Err(format!("`{at}` ({name}) has no property `{token}`")),
            }
        }
        "JsonObject" | "Union" | "" => Ok(()),
        scalar => Err(format!("`{at}` is a {scalar}, it has no `{token}`")),
    }
}

/// `{kind, schema?, int64?, item?}` of a parameter of type `ty`, when workflows can send it:
/// a scalar, an enum or a list of either.
fn param_kind(types: &Value, ty: &Value) -> Option<Value> {
    let id = ty["id"].as_str()?;
    let scalar = |kind: &str| Some(json!({ "kind": kind }));
    match id {
        "String" | "Uri" => scalar("string"),
        "Int16" | "UInt16" | "Int32" => scalar("integer"),
        "Int64" | "UInt64" => Some(json!({ "kind": "integer", "int64": true, "type": id })),
        "Float" | "Double" => scalar("number"),
        "Bool" => scalar("boolean"),
        "Uuid" => scalar("uuid"),
        "Date" => scalar("date"),
        "DateTime" => scalar("datetime"),
        "List" | "Set" => {
            let item = param_kind(types, &ty["inner"])?;
            (item["kind"] != "list").then(|| json!({ "kind": "list", "item": item }))
        }
        "SchemaRef" => {
            let name = ty["name"].as_str()?;
            let schema = &types[name];
            match schema["kind"].as_str()? {
                "string_enum" => Some(json!({
                    "kind": "enum", "schema": name, "values": schema["values"],
                    "open": schema["open"] == true,
                })),
                "string_alias" => scalar("string"),
                "alias" => param_kind(types, &schema["target"]),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Fails when the literal `value` cannot be a value of `kind`. Expressions are checked when
/// the workflow runs.
fn check_literal(value: &Value, kind: &Value, types: &Value, what: &str, at: &At) -> Result<()> {
    if is_expression(value) {
        return Ok(());
    }
    let fits = match kind["kind"].as_str().unwrap_or_default() {
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "enum" => {
            kind["open"] == true
                || array(&kind["values"]).contains(value)
                || array(&types[kind["schema"].as_str().unwrap_or_default()]["values"])
                    .contains(value)
        }
        "list" => {
            let items = value
                .as_array()
                .with_context(|| format!("{at}: {what} is a list, not {value}"))?;
            for item in items {
                check_literal(item, &kind["item"], types, what, at)?;
            }
            true
        }
        _ => value.is_string(),
    };
    ensure!(
        fits,
        "{at}: {what} is {value}, not a value of type {}",
        kind["schema"]
            .as_str()
            .unwrap_or(kind["kind"].as_str().unwrap_or_default())
    );
    Ok(())
}

fn is_expression(value: &Value) -> bool {
    value.get("$expr").is_some() || value.get("$concat").is_some()
}

/// A plain HTTP call of the operation `id` of another source description: sent with the same
/// base URL and credentials as the SDK.
fn http_call(
    doc: &Value,
    id: &str,
    params: Vec<Param>,
    body: Option<Value>,
    at: &At,
) -> Result<Value> {
    let (path, method, _) = operation_in(doc, id)
        .with_context(|| format!("{at}: no operation `{id}` in its source description"))?;
    let mut path_args = Vec::new();
    let mut query = Vec::new();
    let mut headers = Vec::new();
    for param in params {
        let arg = json!({ "name": param.name, "value": param.value });
        match param.location.as_str() {
            "path" => {
                ensure!(
                    path.contains(&format!("{{{}}}", param.name)),
                    "{at}: `{path}` has no path parameter `{}`",
                    param.name
                );
                path_args.push(arg);
            }
            "query" => query.push(arg),
            _ => headers.push(arg),
        }
    }
    let mut rest = path;
    while let Some(start) = rest.find('{') {
        let end = rest[start..].find('}').map_or(rest.len(), |e| start + e);
        let name = &rest[start + 1..end];
        ensure!(
            path_args.iter().any(|a| a["name"] == name),
            "{at}: `{id}` needs the path parameter `{name}`"
        );
        rest = &rest[end..];
    }
    Ok(json!({
        "operation_id": id,
        "method": method.to_uppercase(),
        "path": path,
        "path_args": path_args,
        "query": query,
        "headers": headers,
        "body": body,
    }))
}

/// How plain HTTP steps send the SDK's API key: `{in, name, prefix}`.
fn http_auth(api: &Api) -> Result<Value> {
    let first = (api.security.iter().flatten())
        .find_map(|name| api.security_schemes.iter().find(|s| s.name == *name))
        .or(api.security_schemes.first());
    Ok(match first {
        None => json!({ "in": "header", "name": "Authorization", "prefix": "Bearer " }),
        Some(scheme) => match scheme.kind {
            SchemeKind::Bearer => {
                json!({ "in": "header", "name": "Authorization", "prefix": "Bearer " })
            }
            SchemeKind::ApiKey => json!({
                "in": scheme.location.as_deref().unwrap_or("header"),
                "name": scheme.param,
                "prefix": "",
            }),
            SchemeKind::Basic => bail!(
                "workflows call operations of other source descriptions with an API key, and the API authenticates with HTTP basic"
            ),
        },
    })
}

/// `{text, any}` of a `simple` success criterion: it holds when every clause of one of the
/// `any` groups holds, `||` separating groups and `&&` clauses. A clause is `{subject: "status" |
/// "body" | "header", pointer | name, op, value}`, its value a literal or an expression.
fn criterion(criterion: &Value, scope: &Scope, at: &At) -> Result<Value> {
    only(criterion, &["condition", "type"], "a success criterion", at)?;
    let condition = criterion["condition"].as_str().unwrap_or_default();
    ensure!(
        criterion["type"].as_str().unwrap_or("simple") == "simple",
        "{at}: success criterion `{condition}` is of type {}, workflows read `simple` ones",
        criterion["type"]
    );
    let groups = disjunction(condition).with_context(|| {
        format!("{at}: success criterion `{condition}` has unbalanced parentheses")
    })?;
    let any = (groups.into_iter())
        .map(|clauses| {
            (clauses.into_iter())
                .map(|clause| self::clause(clause, condition, scope, at))
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({ "text": condition, "any": any }))
}

/// The clauses of `condition` as alternatives of clauses that must all hold, parentheses
/// expanded: `(a || b) && c` is `[[a, c], [b, c]]`. `None` when parentheses are unbalanced.
fn disjunction(condition: &str) -> Option<Vec<Vec<&str>>> {
    let mut groups = Vec::new();
    for part in split_outside_quotes(condition, "||")? {
        let mut product = vec![vec![]];
        for factor in split_outside_quotes(part, "&&")? {
            let factor = factor.trim();
            let inner = factor.strip_prefix('(').and_then(|f| f.strip_suffix(')'));
            let alternatives = match inner {
                // Not `(a) == (b)`, whose ends are no pair.
                Some(inner) if split_outside_quotes(inner, "||").is_some() => disjunction(inner)?,
                _ => vec![vec![factor]],
            };
            product = (product.iter())
                .flat_map(|clauses| {
                    (alternatives.iter()).map(move |more| [clauses.clone(), more.clone()].concat())
                })
                .collect();
        }
        groups.extend(product);
    }
    Some(groups)
}

/// `text` split at each `separator` outside quotes and parentheses, `None` when its parentheses
/// are unbalanced.
fn split_outside_quotes<'a>(text: &'a str, separator: &str) -> Option<Vec<&'a str>> {
    let mut parts = Vec::new();
    let (mut quote, mut depth, mut start, mut i) = (None, 0usize, 0, 0);
    while i < text.len() {
        let c = text[i..].chars().next().unwrap();
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '(' => depth += 1,
            None if c == ')' => depth = depth.checked_sub(1)?,
            None if depth == 0 && text[i..].starts_with(separator) => {
                parts.push(&text[start..i]);
                start = i + separator.len();
                i = start;
                continue;
            }
            None => {}
        }
        i += c.len_utf8();
    }
    parts.push(&text[start..]);
    (depth == 0).then_some(parts)
}

fn clause(clause: &str, condition: &str, scope: &Scope, at: &At) -> Result<Value> {
    let unsupported = || {
        anyhow::anyhow!(
            "{at}: success criterion `{condition}` is not `<subject> <op> <value>`, the subject `$statusCode`, `$response.body#/<json-pointer>` or `$response.header.<name>`, the value a literal or an expression"
        )
    };
    let quote = clause.find(['"', '\'']).unwrap_or(clause.len());
    let (index, op) = ["==", "!=", "<=", ">=", "<", ">"]
        .iter()
        .filter_map(|op| Some((clause[..quote].find(op)?, *op)))
        .min_by_key(|(index, op)| (*index, std::cmp::Reverse(op.len())))
        .ok_or_else(unsupported)?;
    let subject = clause[..index].trim();
    let right = clause[index + op.len()..].trim();
    let value = match right.starts_with('$') {
        true => json!({ "$expr": expression(right, scope, at)? }),
        false => literal(right).ok_or_else(unsupported)?,
    };
    let mut out = match (subject, header_name(subject)) {
        ("$statusCode", _) => json!({ "subject": "status" }),
        (_, Some(name)) => json!({ "subject": "header", "name": name }),
        _ => {
            json!({ "subject": "body", "pointer": body_pointer(subject).ok_or_else(unsupported)? })
        }
    };
    let literal = !is_expression(&value);
    ensure!(
        !literal || value.is_number() || !(op.contains('<') || op.contains('>')),
        "{at}: success criterion `{condition}` orders a value other than a number"
    );
    ensure!(
        !literal || out["subject"] != "status" || value.is_number(),
        "{at}: success criterion `{condition}` compares the status with something else than a number"
    );
    out["op"] = op.into();
    out["value"] = value;
    Ok(out)
}

/// The lowercase name of the header `$response.header.<name>` reads.
fn header_name(expression: &str) -> Option<String> {
    let name = expression.strip_prefix("$response.header.")?;
    (!name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
    .then(|| name.to_ascii_lowercase())
}

/// The JSON pointer of `$response.body` or `$response.body#/<pointer>`.
fn body_pointer(expression: &str) -> Option<String> {
    let rest = expression.strip_prefix("$response.body")?;
    match rest.strip_prefix('#') {
        None if rest.is_empty() => Some(String::new()),
        Some(pointer) if pointer.is_empty() || pointer.starts_with('/') => Some(pointer.to_owned()),
        _ => None,
    }
}

/// A literal of a condition: a JSON scalar, or text in single quotes.
fn literal(text: &str) -> Option<Value> {
    if let Some(inner) = text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        return Some(inner.replace("''", "'").into());
    }
    serde_json::from_str::<Value>(text)
        .ok()
        .filter(|v| !v.is_array() && !v.is_object())
}

/// `{after, limit}` of the `retry` action of `onFailure`, or `null`.
fn retry(actions: &Value, at: &At) -> Result<Value> {
    let actions = array(actions);
    let Some(action) = actions.first() else {
        return Ok(Value::Null);
    };
    ensure!(
        actions.len() == 1 && action["type"] == "retry" && action.get("reference").is_none(),
        "{at}: `onFailure` takes one `retry` action, the only one workflows support"
    );
    only(
        action,
        &["name", "type", "retryAfter", "retryLimit"],
        "a failure action",
        at,
    )?;
    let after = match &action["retryAfter"] {
        Value::Null => 0.0,
        value => value
            .as_f64()
            .filter(|s| *s >= 0.0)
            .with_context(|| format!("{at}: `retryAfter` is {value}, not a number of seconds"))?,
    };
    let limit = match &action["retryLimit"] {
        Value::Null => 1,
        value => value
            .as_u64()
            .with_context(|| format!("{at}: `retryLimit` is {value}, not a count"))?,
    };
    Ok(json!({ "after_ms": (after * 1000.0).round() as u64, "limit": limit }))
}

/// `value`, its runtime expressions replaced by `{"$expr": ...}` and `{"$concat": [...]}`.
fn template(value: &Value, scope: &Scope, at: &At) -> Result<Value> {
    Ok(match value {
        Value::String(text) => text_template(text, scope, at)?,
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| template(v, scope, at))
                .collect::<Result<_>>()?,
        ),
        Value::Object(map) => {
            let mut out = Map::new();
            for (key, item) in map {
                ensure!(
                    key != "$expr" && key != "$concat",
                    "{at}: `{key}` is a reserved property name"
                );
                out.insert(key.clone(), template(item, scope, at)?);
            }
            Value::Object(out)
        }
        other => other.clone(),
    })
}

fn text_template(text: &str, scope: &Scope, at: &At) -> Result<Value> {
    if text.starts_with('$') && text[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
        return Ok(json!({ "$expr": expression(text, scope, at)? }));
    }
    if !text.contains("{$") {
        return Ok(text.into());
    }
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("{$") {
        let end = (rest[start..].find('}'))
            .with_context(|| format!("{at}: `{text}` opens `{{$` without closing it"))?;
        if start > 0 {
            parts.push(Value::from(&rest[..start]));
        }
        let inner = &rest[start + 1..start + end];
        parts.push(json!({ "$expr": expression(inner, scope, at)? }));
        rest = &rest[start + end + 1..];
    }
    if !rest.is_empty() {
        parts.push(rest.into());
    }
    Ok(json!({ "$concat": parts }))
}

/// The name an expression reads: `inputs.<name>` or `steps.<id>.outputs.<name>`.
fn expression(text: &str, scope: &Scope, at: &At) -> Result<String> {
    if let Some(name) = text.strip_prefix("$inputs.") {
        ensure!(
            scope.inputs.contains(name),
            "{at}: `{text}` reads an input that `inputs` does not declare (only top-level inputs can be read)"
        );
        return Ok(format!("inputs.{name}"));
    }
    if let Some(rest) = text.strip_prefix("$steps.") {
        let (step, output) = rest
            .split_once(".outputs.")
            .with_context(|| format!("{at}: `{text}` reads no step output"))?;
        let outputs = scope
            .outputs
            .get(step)
            .with_context(|| format!("{at}: `{text}` reads a step that has not run before"))?;
        ensure!(
            outputs.contains(output),
            "{at}: `{text}`: step `{step}` has no output `{output}`"
        );
        return Ok(format!("steps.{step}.outputs.{output}"));
    }
    bail!(
        "{at}: `{text}` is not supported in workflows, which read `$inputs.<name>` and `$steps.<id>.outputs.<name>`"
    )
}

#[cfg(test)]
mod tests;
