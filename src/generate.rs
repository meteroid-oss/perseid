use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context, Result, bail, ensure};
use camino::Utf8PathBuf;
use itertools::Itertools as _;
use serde_json::Value;
use sha2::Digest as _;
use tracing_subscriber::prelude::*;

use crate::{
    assets,
    config::{Config, Sdk, Source},
    format, fsx, generator,
    spec::{self, FailOnError, Report},
};

pub struct Options {
    pub check: bool,
    pub format: bool,
}

#[derive(Debug, PartialEq)]
pub enum Change {
    Added(PathBuf),
    Modified(PathBuf),
    Removed(PathBuf),
}

impl std::fmt::Display for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Change::Added(p) => write!(f, "+ {}", p.display()),
            Change::Modified(p) => write!(f, "~ {}", p.display()),
            Change::Removed(p) => write!(f, "- {}", p.display()),
        }
    }
}

/// The template of `api.md`, the API reference at the root of every SDK.
const API_REFERENCE: &str = "api_reference";

/// The template of the F# SDK's `.props` file, which lists its sources in compilation order.
const COMPILE_ORDER: &str = "compile_order";

/// Where each template renders to, and where the runtime goes, relative to the SDK root.
fn layout(language: &str, context: &Value) -> (PathBuf, Vec<(&'static str, PathBuf)>) {
    let runtime = PathBuf::from(match language {
        "rust" | "typescript" => "src".to_owned(),
        "python" => context["package_name"]
            .as_str()
            .unwrap()
            .replace(['.', '-'], "_"),
        "csharp" | "fsharp" => context["package_name"].as_str().unwrap().to_owned(),
        "java" => format!(
            "src/main/java/{}",
            context["java_package"].as_str().unwrap().replace('.', "/")
        ),
        _ => ".".to_owned(),
    });
    let (api, models) = match language {
        "go" => (runtime.clone(), runtime.clone()),
        "csharp" | "fsharp" => (runtime.join("Api"), runtime.join("Models")),
        _ => (runtime.join("api"), runtime.join("models")),
    };
    let summary = match language {
        "rust" | "python" => api.clone(),
        _ => runtime.clone(),
    };
    let mut tasks = vec![
        ("api_resource", api.clone()),
        ("api_summary", summary),
        ("component_type", models.clone()),
    ];
    match language {
        "java" => tasks.push(("operation_options", api)),
        "csharp" => {
            tasks.push(("operation_options", api));
            tasks.push(("component_type_summary", models));
        }
        "fsharp" => {
            tasks.push(("component_type_summary", models));
            tasks.push((COMPILE_ORDER, runtime.clone()));
        }
        "go" => {}
        _ => tasks.push(("component_type_summary", models)),
    }
    tasks.push((API_REFERENCE, PathBuf::from(".")));
    // The F# SDK has generated round trips only.
    if context["tests"] == true && language == "fsharp" {
        if context["round_trips"] == true {
            tasks.push(("api_round_trips", round_trips_dir(language, context)));
        }
    } else if context["tests"] == true {
        let tests = tests_dir(language, context);
        tasks.push(("api_test", tests.clone()));
        tasks.push(("api_test_summary", tests));
        if context["round_trips"] == true {
            tasks.push(("api_round_trips", round_trips_dir(language, context)));
        }
        tasks.push(("api_workflows", round_trips_dir(language, context)));
    }
    (runtime, tasks)
}

/// Where the round trips of the models go, relative to the SDK root.
fn round_trips_dir(language: &str, context: &Value) -> PathBuf {
    match language {
        "rust" => PathBuf::from("tests"),
        _ => tests_dir(language, context),
    }
}

/// The samples the round trips decode and encode, relative to the SDK root.
fn round_trips_data(language: &str, context: &Value) -> PathBuf {
    let dir = match language {
        "go" => PathBuf::from("testdata"),
        "java" => PathBuf::from(format!(
            "src/test/resources/{}/api",
            context["java_package"].as_str().unwrap().replace('.', "/")
        )),
        _ => round_trips_dir(language, context),
    };
    dir.join("round_trips.json")
}

/// Where the generated tests go, relative to the SDK root.
fn tests_dir(language: &str, context: &Value) -> PathBuf {
    let package = context["package_name"].as_str().unwrap();
    PathBuf::from(match language {
        "rust" | "typescript" => "tests/api".to_owned(),
        "python" => "tests".to_owned(),
        "java" => format!(
            "src/test/java/{}/api",
            context["java_package"].as_str().unwrap().replace('.', "/")
        ),
        "csharp" | "fsharp" => format!("{package}.Tests"),
        _ => ".".to_owned(),
    })
}

pub(crate) fn extension(language: &str) -> &str {
    match language {
        "rust" => "rs",
        "typescript" => "ts",
        "python" => "py",
        "csharp" => "cs",
        "fsharp" => "fs",
        other => other,
    }
}

/// Directories never scanned for stale files: dependencies, build output and VCS metadata.
fn skipped(name: &str) -> bool {
    name.starts_with('.')
        || name.starts_with("perseid-stage-")
        || matches!(
            name,
            "node_modules"
                | "target"
                | "build"
                | "dist"
                | "vendor"
                | "__pycache__"
                | "venv"
                | "bin"
                | "obj"
        )
}

/// Collects `extension` files under `root` (relative to `dir`), so directories that no longer
/// receive any generated file are still checked for leftovers.
fn scan_sources(
    dir: &Path,
    root: &Path,
    extension: &str,
    out: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let Ok(entries) = std::fs::read_dir(dir.join(root)) else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let path = clean(&root.join(&name));
        if entry.file_type()?.is_dir() {
            if !skipped(&name.to_string_lossy()) {
                scan_sources(dir, &path, extension, out)?;
            }
        } else if path.extension().is_some_and(|e| e == extension) {
            out.insert(path);
        }
    }
    Ok(())
}

/// The API model of `sdk`, before each template kind shapes it further.
pub(crate) fn sdk_api(
    config: &Config,
    sdk: &Sdk,
    context: &Value,
    spec: &str,
) -> Result<crate::api::Api> {
    let mut api = spec::api(spec, &config.filters_for(sdk))?;
    if sdk.language == "go" {
        api.hoist_inline_variants();
    }
    if sdk.language == "rust" {
        api.leave_shared_fields_to_variants();
    }
    api.drop_unsendable(sdk.language);
    let (best_match, untyped) = api.settle_object_unions(context);
    if best_match > 0 {
        tracing::warn!(
            "unions of objects that no property tells apart, decoded as their best-matching \
             variant: {best_match}"
        );
    }
    if untyped > 0 {
        tracing::warn!(
            "unions of objects that no property tells apart, left as untyped JSON: {untyped} \
             (`untagged_unions = \"best-match\"` types them)"
        );
    }
    Ok(api)
}

/// What renders into a generated tree, relative to its root: each template with its folder and
/// the extension of its files, then the runtime.
pub(crate) struct Layout {
    /// The folder holding each `<template>.<extension>.jinja`.
    pub templates: PathBuf,
    pub tasks: Vec<(String, PathBuf, String)>,
    /// The folder of runtime files, if any, and where they go.
    pub runtime: (PathBuf, PathBuf),
    /// Where the runtime files come from, as errors name them.
    pub origin: String,
}

/// Renders templates, then runtime files, into `stage`. Returns their paths relative to it.
fn render(
    config: &Config,
    root: &Path,
    sdk: &Sdk,
    context: &Value,
    spec: &str,
    stage: &Path,
) -> Result<Vec<PathBuf>> {
    let language = sdk.language;
    let assets_dir = tempfile::tempdir()?;
    assets::materialize(
        language,
        Some(&config.overrides_dir(root)),
        assets_dir.path(),
    )?;
    let (runtime, tasks) = layout(language, context);
    let extension = extension(language);
    let layout = Layout {
        templates: assets_dir.path().join("templates").join(language),
        tasks: (tasks.into_iter())
            .map(|(template, output)| {
                let output_extension = match template {
                    API_REFERENCE => "md",
                    COMPILE_ORDER => "props",
                    _ => extension,
                };
                (template.to_owned(), output, output_extension.to_owned())
            })
            .collect(),
        runtime: (assets_dir.path().join("runtime").join(language), runtime),
        origin: format!("runtime/{language}"),
    };
    let api = sdk_api(config, sdk, context, spec)?;
    let mut globals = serde_json::Map::from_iter([("sdk".to_owned(), context.clone())]);
    if context["tests"] == true && !config.workflows.is_empty() {
        globals.insert("workflows".to_owned(), workflows(config, root, spec, &api)?);
    }
    let mut produced = draw(&api, &globals, &layout, context, extension, stage)?;
    if context["tests"] == true && context["round_trips"] == true && !api.types.is_empty() {
        let path = clean(&round_trips_data(language, context));
        fsx::write(
            &stage.join(&path),
            crate::samples::round_trips(&api.types).as_bytes(),
        )?;
        produced.push(path);
    }
    checked(stage, &produced)?;
    Ok(produced)
}

/// The workflows of perseid.toml's Arazzo files, compiled against the SDK's `api`.
fn workflows(config: &Config, root: &Path, spec: &str, api: &crate::api::Api) -> Result<Value> {
    let documents = crate::arazzo::load(&config.workflows, root)?;
    let value: Value = serde_json::from_str(spec)?;
    let spec = crate::arazzo::Spec {
        location: &config.spec,
        root,
        value: &value,
        api,
    };
    crate::arazzo::compile(&documents, &spec)
}

/// Renders the templates of `layout` against `api` as the SDK of `extension` sees it, then copies
/// its runtime with `tokens` substituted, into `stage`. Returns their paths relative to it.
pub(crate) fn draw(
    api: &crate::api::Api,
    globals: &serde_json::Map<String, Value>,
    layout: &Layout,
    tokens: &Value,
    extension: &str,
    stage: &Path,
) -> Result<Vec<PathBuf>> {
    let mut produced = Vec::new();
    let mut api = api.clone();
    for (template, output, output_extension) in &layout.tasks {
        let models = extension == "rs" && template == "component_type";
        let template = layout
            .templates
            .join(format!("{template}.{output_extension}.jinja"));
        let template = template.to_str().context("non UTF-8 path")?.to_owned();
        let out = Utf8PathBuf::from_path_buf(stage.join(output))
            .map_err(|p| anyhow::anyhow!("non UTF-8 path {}", p.display()))?;
        let paths = generator::generate_with_output_context(
            api.clone(),
            template,
            &out,
            true,
            globals.clone(),
            Some(output.to_str().unwrap()),
            extension,
        )?;
        for path in paths {
            produced.push(clean(path.as_std_path().strip_prefix(stage)?));
        }
        if models {
            api.model_aliases = crate::model_aliases::alias_duplicates(&api.types, &out)?;
        }
    }
    let (runtime_dir, runtime) = &layout.runtime;
    if runtime_dir.is_dir() {
        for file in assets::walk_sources(runtime_dir)? {
            let source = file.strip_prefix(runtime_dir)?;
            let origin = format!("{}/{}", layout.origin, source.display());
            let Some(relative) = feature_path(source, tokens) else {
                continue;
            };
            let name = self::tokens(relative.to_str().unwrap(), tokens)?;
            ensure!(
                inside(Path::new(&name)),
                "{origin} goes to {name:?}, outside the generated folder"
            );
            let text =
                std::fs::read_to_string(&file).with_context(|| format!("reading {origin}"))?;
            let content = self::tokens(&text, tokens)?;
            let path = clean(&runtime.join(name));
            ensure!(
                marked(&path, &content),
                "{} lacks the `@generated` marker in its first lines: add it to {origin}",
                path.display()
            );
            fsx::write(&stage.join(&path), content.as_bytes())?;
            produced.push(path);
        }
    }
    Ok(produced)
}

/// Fails unless each of `produced` is generated once and carries the `@generated` marker.
pub(crate) fn checked(stage: &Path, produced: &[PathBuf]) -> Result<()> {
    let mut seen = BTreeSet::new();
    for path in produced {
        ensure!(seen.insert(path), "{} is generated twice", path.display());
        ensure!(
            generated(&stage.join(path)),
            "{} lacks the `@generated` marker in its first lines, templates must emit it",
            path.display()
        );
    }
    Ok(())
}

/// Runtime files under `features/<name>/` are only installed when `sdk.<name>` is true.
fn feature_path<'a>(relative: &'a Path, context: &Value) -> Option<&'a Path> {
    let mut parts = relative.components();
    if parts.next()?.as_os_str() != "features" {
        return Some(relative);
    }
    let feature = parts.next()?.as_os_str().to_str()?;
    (context.get(feature) == Some(&Value::Bool(true))).then_some(parts.as_path())
}

/// Substitutes `@@UPPER_SNAKE@@` tokens (digits allowed after the first letter) with `sdk` context values.
pub(crate) fn tokens(source: &str, context: &Value) -> Result<String> {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("@@") {
        let Some(len) = rest[start + 2..].find("@@") else {
            break;
        };
        let key = &rest[start + 2..start + 2 + len];
        if !key.starts_with(|c: char| c.is_ascii_uppercase())
            || !key
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        {
            out.push_str(&rest[..start + 2]);
            rest = &rest[start + 2..];
            continue;
        }
        let value = context
            .get(key.to_lowercase())
            .with_context(|| format!("unknown runtime token @@{key}@@"))?;
        out.push_str(&rest[..start]);
        match value {
            Value::String(s) => out.push_str(s),
            other => out.push_str(&other.to_string()),
        }
        rest = &rest[start + 4 + len..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Whether `path` names a file below the folder it is relative to.
pub(crate) fn inside(path: &Path) -> bool {
    use std::path::Component::{CurDir, Normal};
    path.components().any(|c| matches!(c, Normal(_)))
        && path.components().all(|c| matches!(c, Normal(_) | CurDir))
}

pub(crate) fn clean(path: &Path) -> PathBuf {
    path.components()
        .filter(|c| *c != std::path::Component::CurDir)
        .collect()
}

fn generated(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|s| marked(path, &s))
}

/// Generates one SDK into `dir`. With `check`, only reports what would change.
pub fn sdk(
    config: &Config,
    root: &Path,
    sdk: &Sdk,
    dir: &Path,
    spec: &str,
    options: &Options,
) -> Result<Vec<Change>> {
    std::fs::create_dir_all(dir)?;
    let context = config.context(sdk, dir);
    if context["round_trips"] == true && context["tests"] != true {
        eprintln!("warning: `round_trips = true` needs `tests`, which is false: no round trips");
    }
    if sdk.language == "go" && config.go_module(sdk).is_none() {
        eprintln!(
            "warning: the Go module path is `{}`, as neither a `repo` nor an `origin` remote tells where the SDK lives: set `module` under [go]",
            context["go_module"].as_str().unwrap_or_default()
        );
    }
    let stage = stage(dir)?;
    let produced = logged(sdk.language, || {
        render(config, root, sdk, &context, spec, stage.path())
    })?;
    if options.format {
        format::format(sdk.language, dir, &staged(dir, stage.path(), &produced))?;
    }
    let (runtime, _) = layout(sdk.language, &context);
    // Tests left over after `tests = false` or `round_trips = false`.
    let scan = Scan {
        roots: vec![
            runtime,
            tests_dir(sdk.language, &context),
            round_trips_dir(sdk.language, &context),
        ],
        extensions: vec![extension(sdk.language).to_owned()],
        files: vec![clean(&round_trips_data(sdk.language, &context))],
    };
    settle(
        dir,
        stage.path(),
        produced,
        &Stale::Scan(scan),
        options.check,
    )
}

/// A folder under `dir` that generated files are staged in before they replace those of `dir`.
pub(crate) fn stage(dir: &Path) -> Result<tempfile::TempDir> {
    Ok(tempfile::Builder::new()
        .prefix("perseid-stage-")
        .tempdir_in(dir)?)
}

/// The paths `render` produced in `stage`, relative to `dir`.
pub(crate) fn staged(dir: &Path, stage: &Path, produced: &[PathBuf]) -> Vec<PathBuf> {
    let stage = stage.strip_prefix(dir).unwrap();
    produced.iter().map(|p| stage.join(p)).collect()
}

/// The sorted paths `render` produced, failing when generating `name` logged errors.
pub(crate) fn logged(
    name: &str,
    render: impl FnOnce() -> Result<Vec<PathBuf>>,
) -> Result<Vec<PathBuf>> {
    let failed = Arc::new(AtomicBool::new(false));
    let subscriber = tracing_subscriber::registry()
        .with(Report)
        .with(FailOnError(failed.clone()));
    let produced = tracing::subscriber::with_default(subscriber, render);
    spec::report_held_back();
    let mut produced = produced?;
    produced.sort();
    if failed.load(Ordering::SeqCst) {
        bail!("{name} generation logged errors");
    }
    Ok(produced)
}

/// Which generated files of a tree, no longer produced, are removed.
pub(crate) enum Stale {
    /// Those found beside the produced files or under the folders of the scan: an SDK's tree is
    /// perseid's alone.
    Scan(Scan),
    /// Those [`GENERATION`] lists from the last generation: a pack's target also holds files that
    /// other tools generate.
    Recorded,
}

/// Where generated files no longer produced may be left, relative to the generated root.
pub(crate) struct Scan {
    /// Folders searched for files of `extensions`, through their subfolders.
    pub roots: Vec<PathBuf>,
    pub extensions: Vec<String>,
    pub files: Vec<PathBuf>,
}

/// Brings the files `produced` in `stage` to `dir`, removes the generated files of `dir` it no
/// longer produces, and records the generation. With `check`, only reports what would change.
pub(crate) fn settle(
    dir: &Path,
    stage: &Path,
    produced: Vec<PathBuf>,
    stale: &Stale,
    check: bool,
) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    let mut handwritten = Vec::new();
    let mut dirs = BTreeSet::new();
    let mut digest = sha2::Sha256::new();
    for path in &produced {
        let new = std::fs::read(stage.join(path))?;
        digest.update(path.to_string_lossy().as_bytes());
        digest.update([0]);
        digest.update(&new);
        digest.update([0]);
        match std::fs::read(dir.join(path)) {
            Ok(old) if old == new => {}
            Ok(_) if !generated(&dir.join(path)) => handwritten.push(path.clone()),
            Ok(_) => changes.push((Change::Modified(path.clone()), Some(new))),
            Err(_) => changes.push((Change::Added(path.clone()), Some(new))),
        }
        dirs.insert(path.parent().unwrap_or(Path::new("")).to_owned());
    }
    ensure!(
        handwritten.is_empty(),
        "refusing to overwrite files without the `@generated` marker: {}. Delete or rename them \
         to let perseid generate these paths",
        handwritten
            .iter()
            .map(|p| p.display().to_string())
            .join(", ")
    );
    let mut candidates = BTreeSet::new();
    let recorded = match stale {
        Stale::Scan(scan) => {
            for relative in dirs {
                let Ok(entries) = std::fs::read_dir(dir.join(&relative)) else {
                    continue;
                };
                for entry in entries {
                    candidates.insert(relative.join(entry?.file_name()));
                }
            }
            for root in &scan.roots {
                for extension in &scan.extensions {
                    scan_sources(dir, root, extension, &mut candidates)?;
                }
            }
            candidates.extend(scan.files.iter().cloned());
            None
        }
        Stale::Recorded => {
            let recorded = recorded(dir);
            candidates.extend(recorded.iter().cloned());
            Some(recorded)
        }
    };
    let produced: BTreeSet<_> = produced.into_iter().collect();
    for path in candidates {
        if dir.join(&path).is_file() && !produced.contains(&path) && generated(&dir.join(&path)) {
            changes.push((Change::Removed(path), None));
        }
    }
    // Rewritten only along with other changes: a spec change leaving the SDK alone then needs no
    // release for targets, which compare it with the one at the release tag.
    if !changes.is_empty() || recorded.is_some_and(|r| r != produced) {
        let marker = PathBuf::from(GENERATION);
        let paths = matches!(stale, Stale::Recorded).then_some(&produced);
        let content = generation(&digest.finalize(), paths);
        match std::fs::read(dir.join(&marker)) {
            Ok(old) if old == content => {}
            Ok(_) => changes.push((Change::Modified(marker), Some(content))),
            Err(_) => changes.push((Change::Added(marker), Some(content))),
        }
    }
    if !check {
        for (change, content) in &changes {
            match (change, content) {
                (Change::Removed(path), _) => {
                    std::fs::remove_file(dir.join(path))?;
                    // Its directory goes too when nothing else is left in it.
                    let _ = std::fs::remove_dir(dir.join(path).parent().unwrap());
                }
                (Change::Added(path) | Change::Modified(path), Some(content)) => {
                    fsx::write(&dir.join(path), content)?
                }
                _ => unreachable!(),
            }
        }
    }
    let mut changes: Vec<_> = changes.into_iter().map(|(c, _)| c).collect();
    changes.sort_by_key(|c| match c {
        Change::Added(p) | Change::Modified(p) | Change::Removed(p) => p.clone(),
    });
    Ok(changes)
}

/// Where each SDK records what perseid last generated in it, relative to its directory.
pub const GENERATION: &str = ".perseid/generation.json";

/// The text of [`GENERATION`], from the digest of the generated files, and their `paths` when
/// they are recorded.
fn generation(digest: &[u8], paths: Option<&BTreeSet<PathBuf>>) -> Vec<u8> {
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    let mut record = serde_json::json!({
        "generated": "this file is @generated by perseid",
        "files": format!("sha256:{hex}"),
    });
    if let Some(paths) = paths {
        let paths = paths
            .iter()
            .map(|p| p.iter().map(|c| c.to_string_lossy()).join("/"));
        record["paths"] = paths.collect();
    }
    (serde_json::to_string_pretty(&record).unwrap_or_default() + "\n").into_bytes()
}

/// The paths [`GENERATION`] in `dir` records, those leaving `dir` ignored: none before a first
/// generation.
fn recorded(dir: &Path) -> BTreeSet<PathBuf> {
    let text = std::fs::read_to_string(dir.join(GENERATION)).unwrap_or_default();
    let record: Value = serde_json::from_str(&text).unwrap_or_default();
    (record["paths"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .map(|p| clean(Path::new(p)))
        .filter(|p| inside(p))
        .collect()
}

pub fn load_spec(config: &Config, root: &Path, over: Option<&str>) -> Result<String> {
    let location = over.unwrap_or(&config.spec);
    if let Source::File(file) = Source::parse(location)
        && !root.join(file).exists()
    {
        let here =
            crate::github::origin_repo(root).unwrap_or_else(|| "<owner/this-repository>".into());
        bail!(
            "{file} doesn't exist yet: preview with `perseid generate --spec <path|url>`, or run `npx perseid connect {here}` in the repository holding the spec to push it here"
        );
    }
    spec::read(location, root)
}

/// The paths generating `sdk` writes, relative to its directory.
pub fn planned(config: &Config, root: &Path, sdk: &Sdk, spec: &str) -> Result<Vec<PathBuf>> {
    let stage = tempfile::tempdir()?;
    let context = config.context(sdk, stage.path());
    let subscriber = tracing_subscriber::registry();
    tracing::subscriber::with_default(subscriber, || {
        render(config, root, sdk, &context, spec, stage.path())
    })
}

/// Whether a file's text starts with perseid's marker: `@generated`, or for Go the
/// `// Code generated ... DO NOT EDIT.` line Go tools recognize.
pub fn marked(path: &Path, text: &str) -> bool {
    let go = path.extension().is_some_and(|e| e == "go");
    text.lines().take(3).any(|l| match go {
        true => l.starts_with("// Code generated by perseid"),
        false => l.to_lowercase().contains("this file is @generated"),
    })
}

/// The changes of each SDK, named with the directory `places` gives it, if any.
pub fn summary(
    changes: &BTreeMap<String, Vec<Change>>,
    places: &BTreeMap<String, String>,
) -> String {
    let listed = changes.values().map(Vec::len).sum::<usize>() <= 30;
    let mut out = String::new();
    for (name, changes) in changes {
        let name = match places.get(name) {
            Some(place) => format!("{name} ({place})"),
            None => name.clone(),
        };
        let count = |f: fn(&Change) -> bool| changes.iter().filter(|c| f(c)).count();
        let (added, modified, removed) = (
            count(|c| matches!(c, Change::Added(_))),
            count(|c| matches!(c, Change::Modified(_))),
            count(|c| matches!(c, Change::Removed(_))),
        );
        out += &match changes.len() {
            0 => format!("{name}: up to date\n"),
            _ => format!("{name}: {added} added, {modified} modified, {removed} removed\n"),
        };
        if listed {
            changes.iter().for_each(|c| out += &format!("  {c}\n"));
        }
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn runtime_files_stay_in_the_generated_folder() {
        let runtime = tempfile::tempdir().unwrap();
        let file = runtime.path().join("@@WHERE@@/x.rs");
        fsx::write(&file, b"// This file is @generated by perseid.\n").unwrap();
        let stage = tempfile::tempdir().unwrap();
        let layout = Layout {
            templates: PathBuf::new(),
            tasks: vec![],
            runtime: (runtime.path().to_owned(), PathBuf::from("src")),
            origin: "packs/cli/runtime".into(),
        };
        let draw = |place: &str| {
            let tokens = json!({ "where": place });
            draw(
                &Default::default(),
                &Default::default(),
                &layout,
                &tokens,
                "rs",
                stage.path(),
            )
        };
        assert_eq!(draw("io").unwrap(), [PathBuf::from("src/io/x.rs")]);
        for place in ["../..", "/etc"] {
            let error = format!("{:#}", draw(place).unwrap_err());
            assert!(
                error.contains("packs/cli/runtime/@@WHERE@@/x.rs goes to")
                    && error.ends_with("outside the generated folder"),
                "{error}"
            );
        }
    }

    #[test]
    fn tokens_with_digits_are_substituted() {
        let context = json!({ "int64": "bigint", "client_name": "Acme" });
        assert_eq!(
            tokens("@@INT64@@ @@CLIENT_NAME@@ a@@b@@ @@1@@", &context).unwrap(),
            "bigint Acme a@@b@@ @@1@@"
        );
    }
}
