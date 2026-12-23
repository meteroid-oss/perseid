use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use heck::{ToKebabCase, ToShoutySnakeCase, ToSnakeCase};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::spec::{Filters, IncludeMode};

pub const FILE: &str = "perseid.toml";
pub const LANGUAGES: [&str; 7] = [
    "rust",
    "typescript",
    "python",
    "go",
    "java",
    "csharp",
    "fsharp",
];
pub const SCHEMA_URL: &str =
    "https://raw.githubusercontent.com/meteroid-oss/perseid/main/perseid.schema.json";

/// perseid.toml: the SDKs to generate, and the OpenAPI spec they are generated from.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "perseid.toml")]
pub struct Config {
    /// The OpenAPI document (3.0 or 3.1, JSON or YAML) generated from: a path relative to
    /// perseid.toml, where `perseid connect` pushes it from another repository, or an http(s) URL.
    #[serde(default = "default_spec")]
    pub spec: String,
    /// The repository pushing the spec here with the hosted perseid App, which `perseid connect`
    /// adds: it gets Contents write on this repository, and needs no App itself.
    #[serde(rename = "source")]
    pub pushed_from: Option<PushedFrom>,
    /// Client name, in any form (`Acme`, `acme-api`, `Acme API`): the `AcmeApi` client, the
    /// `acme_api` and `acme-api` packages.
    #[serde(deserialize_with = "client_name")]
    #[schemars(with = "String")]
    pub name: String,
    /// The SDKs to generate. A language table only overrides the settings of a listed SDK.
    #[serde(default)]
    pub sdks: Vec<Language>,
    /// Default repository of every SDK: `owner/name-{lang}` gives each its own (`{lang}` is the
    /// language: `typescript`, `python`…), `owner/name` holds them all in folders named after
    /// their language. Without it, the SDKs live next to perseid.toml.
    pub repo: Option<String>,
    /// `false` leaves out the release-please files and the release workflow `perseid init` writes.
    pub release: Option<bool>,
    /// `true` makes `sdks.yml` enable auto-merge on the SDK pull requests, and on the release PRs
    /// they lead to: SDKs whose tests pass are merged and released unattended.
    pub auto_merge: Option<bool>,
    /// Package metadata written into the manifests `perseid generate` creates.
    #[serde(default, rename = "metadata")]
    pub package: Package,
    /// API base URL the clients default to: the spec's first absolute server unless set, none
    /// for `""`.
    pub base_url: Option<String>,
    /// Prefix of the SDK's own headers, such as `{prefix}-retry-count`: the kebab-case `name`
    /// by default.
    pub header_prefix: Option<String>,
    /// `true` when the API deduplicates POST requests by `Idempotency-Key`: the SDKs then send
    /// one with every POST, and retry them. Otherwise only POSTs given a key are retried.
    pub idempotency_keys: Option<bool>,
    /// Prefix of the `User-Agent` header: the kebab-case `name` by default.
    pub user_agent: Option<String>,
    /// Headers every request sends unless the caller sets them, such as an API version:
    /// `{ Acme-Version = "{info.version}" }`, `{info.version}` being the spec's `info.version`.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Installs the Standard Webhooks signature verifier in every SDK.
    pub webhooks: Option<bool>,
    /// `false` leaves out the tests generated with each SDK, one per operation.
    pub tests: Option<bool>,
    /// Also generates a test decoding and encoding sample JSON of every model, with `tests`.
    pub round_trips: Option<bool>,
    /// Arazzo 1.0 files, relative to perseid.toml (`*` matches in file names): each workflow
    /// becomes a test of every SDK, run against the server of `<ENV_PREFIX>_TEST_BASE_URL`.
    #[serde(default)]
    pub workflows: Vec<String>,
    /// Default request timeout, in seconds: 60 by default.
    pub timeout: Option<u64>,
    /// How unions decode objects that no rule tells apart.
    pub untagged_unions: Option<UntaggedUnions>,
    /// How values of some `format`s are typed, in every SDK.
    #[serde(default)]
    pub types: Types,
    /// Method names by operation id, over the resource-style names.
    #[serde(default, rename = "methods")]
    pub names: BTreeMap<String, String>,
    /// Resources by operation id, over the ones derived from tags and paths: `workspaces.peers`
    /// puts the method in `client.workspaces.peers`, `workspaces` in the top-level resource.
    #[serde(default)]
    pub resources: BTreeMap<String, String>,
    /// Type names by schema name, over the schemas' own: `CreateChatCompletionResponse =
    /// "ChatCompletion"`. References, discriminators and the names of nested types follow.
    #[serde(default)]
    pub models: BTreeMap<String, String>,
    /// Also generates the operations marked `x-internal: true`.
    #[serde(default)]
    pub internal: bool,
    /// Operation ids to generate, leaving out every other operation.
    #[serde(default)]
    pub only: Vec<String>,
    /// Operation ids left out of every SDK.
    #[serde(default)]
    pub exclude: Vec<String>,
    /// `false` pages only the operations that `x-pagination` or a `pagination` rule matches,
    /// not the Stripe- and OpenAI-style lists perseid detects.
    pub detect_pagination: Option<bool>,
    /// Paginated list operations, detected from their query parameter and response shape.
    #[serde(default, deserialize_with = "one_or_many")]
    #[schemars(with = "OneOrMany")]
    pub pagination: Vec<Pagination>,
    /// Directory mirroring `templates/<lang>/…` and `runtime/<lang>/…` to override built-ins:
    /// `.perseid` by default.
    pub overrides: Option<String>,
    /// Values exposed to templates as `sdk.*`.
    #[serde(default)]
    pub context: BTreeMap<String, Value>,
    /// The Rust SDK, a crate.
    #[serde(default, deserialize_with = "target::<Rust, _>")]
    #[schemars(with = "Option<Rust>")]
    pub rust: Option<Target>,
    /// The TypeScript SDK, an npm package.
    #[serde(default, deserialize_with = "target::<TypeScript, _>")]
    #[schemars(with = "Option<TypeScript>")]
    pub typescript: Option<Target>,
    /// The Python SDK, a PyPI package.
    #[serde(default, deserialize_with = "target::<Python, _>")]
    #[schemars(with = "Option<Python>")]
    pub python: Option<Target>,
    /// The Go SDK, a module.
    #[serde(default, deserialize_with = "target::<Go, _>")]
    #[schemars(with = "Option<Go>")]
    pub go: Option<Target>,
    /// The Java SDK, a Maven package.
    #[serde(default, deserialize_with = "target::<Java, _>")]
    #[schemars(with = "Option<Java>")]
    pub java: Option<Target>,
    /// The C# SDK, a NuGet package.
    #[serde(default, deserialize_with = "target::<CSharp, _>")]
    #[schemars(with = "Option<CSharp>")]
    pub csharp: Option<Target>,
    /// The F# SDK, a NuGet package.
    #[serde(default, deserialize_with = "target::<FSharp, _>")]
    #[schemars(with = "Option<FSharp>")]
    pub fsharp: Option<Target>,
    /// What perseid writes besides the SDKs, each into one folder of a repository through pull
    /// requests: `[targets.docs]`.
    #[serde(default)]
    pub targets: BTreeMap<String, TargetTable>,
    #[serde(skip)]
    pub home: Home,
    /// Whether this generation leads to a major release, which moves a Go module of version
    /// 1.x to its `/v2` path.
    #[serde(skip)]
    pub major_release: bool,
}

/// The repository holding perseid.toml: the web URL of its `origin`, and perseid.toml's folder.
#[derive(Default)]
pub struct Home {
    pub url: Option<String>,
    pub dir: String,
}

impl Home {
    fn of(root: &Path) -> Self {
        let prefix = crate::pr::git(root, &["rev-parse", "--show-prefix"]).unwrap_or_default();
        Home {
            url: crate::init::git_remote(root),
            dir: prefix.trim_end_matches('/').to_owned(),
        }
    }

    /// The home of perseid.toml at `path` in the GitHub repository `repo`.
    pub fn github(repo: &str, path: &str) -> Self {
        let dir = Path::new(path).parent().unwrap_or(Path::new(""));
        Home {
            url: Some(format!("https://github.com/{repo}")),
            dir: dir.to_string_lossy().into_owned(),
        }
    }

    /// `owner/name` of the origin, when on github.com.
    pub fn repo(&self) -> Option<&str> {
        self.url.as_deref()?.strip_prefix("https://github.com/")
    }
}

/// A repository allowed to push the spec, by id: a repository recreated under its name has another.
#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PushedFrom {
    /// `owner/name` of the repository pushing the spec, for people: left out with
    /// `perseid connect --private`.
    pub repo: Option<String>,
    /// Its repository id.
    pub id: u64,
    /// The id of the repository holding this file: a copy of it elsewhere grants nothing.
    pub target_id: u64,
}

/// Package metadata written into the manifests `perseid generate` creates.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Package {
    /// One-line summary: `{name} API client` by default.
    pub description: Option<String>,
    /// SPDX license expression.
    pub license: Option<String>,
    /// Project website.
    pub homepage: Option<String>,
    /// URL of the source repository of the SDKs without a `repo`: the `origin` remote of the
    /// repository holding perseid.toml by default. An SDK with a `repo` names that one.
    pub repository: Option<String>,
    /// `Name <email>` of each author.
    #[serde(default)]
    pub authors: Vec<String>,
}

/// An SDK perseid generates.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Rust,
    Typescript,
    Python,
    Go,
    Java,
    Csharp,
    Fsharp,
}

impl Language {
    pub fn name(self) -> &'static str {
        LANGUAGES[self as usize]
    }
}

/// A `[targets.<name>]` table: what perseid writes besides the SDKs, as pull requests on `repo`.
#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TargetTable {
    /// What the target writes: the table's name by default, so `[targets.docs]` is a `docs`
    /// target. Set it to name the table otherwise, such as two `docs` targets. A pack target
    /// takes `pack` instead.
    pub kind: Option<TargetKind>,
    /// `owner/name` of the repository the target writes to.
    pub repo: String,
    /// The only folder perseid writes in `repo`: `api` by default, replaced whole. A pack renders
    /// into the whole repository (`.`) by default.
    pub path: Option<String>,
    /// When its pull request opens: once every SDK generated from the current spec is released
    /// (`sdks`, the default), once the SDK of a language is (`rust`, the default of a pack, which
    /// waits for no other), or with the SDK pull requests (`generate`).
    pub after: Option<After>,
    /// The folder of a pack, relative to perseid.toml: a program wrapping the SDK `wraps` names,
    /// rendered from the pack's templates against that SDK's model.
    pub pack: Option<String>,
    /// The SDK the pack wraps, among `sdks`.
    pub wraps: Option<Language>,
}

/// What a target writes.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    /// The spec and `docs-data.json`, for docs sites showing the reader's SDK language.
    Docs,
}

impl TargetKind {
    pub const ALL: [TargetKind; 1] = [TargetKind::Docs];

    pub fn name(self) -> &'static str {
        match self {
            TargetKind::Docs => "docs",
        }
    }
}

/// When a target's pull request opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum After {
    /// With the SDK pull requests, in the same run.
    Generate,
    /// Once every SDK generated from the current spec is released.
    #[default]
    Sdks,
    /// Once the SDK of this language is released.
    Sdk(Language),
}

impl After {
    /// As perseid.toml writes it.
    pub fn name(self) -> &'static str {
        match self {
            After::Generate => "generate",
            After::Sdks => "sdks",
            After::Sdk(language) => language.name(),
        }
    }
}

impl<'de> Deserialize<'de> for After {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{Error, IntoDeserializer, value};
        let text = String::deserialize(d)?;
        match text.as_str() {
            "generate" => Ok(After::Generate),
            "sdks" => Ok(After::Sdks),
            other => Language::deserialize(other.into_deserializer())
                .map(After::Sdk)
                .map_err(|_: value::Error| {
                    D::Error::custom(format!(
                        "`after = {other:?}`: expected \"sdks\", \"generate\" or a language, among {}",
                        LANGUAGES.join(", ")
                    ))
                }),
        }
    }
}

impl JsonSchema for After {
    fn schema_name() -> String {
        "After".into()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        /// When a target's pull request opens.
        #[derive(JsonSchema)]
        #[serde(untagged)]
        #[allow(dead_code)]
        enum After {
            Stage(Stage),
            Sdk(Language),
        }
        /// When a target's pull request opens, besides once the SDK of a language is released.
        #[derive(JsonSchema)]
        #[serde(rename_all = "lowercase")]
        #[allow(dead_code)]
        enum Stage {
            /// With the SDK pull requests, in the same run.
            Generate,
            /// Once every SDK generated from the current spec is released.
            Sdks,
        }
        After::json_schema(generator)
    }
}

fn default_spec() -> String {
    "openapi.json".into()
}

/// One SDK, as its language table sets it up; the shared settings default to the top-level ones.
#[derive(Default)]
pub struct Target {
    pub path: Option<String>,
    pub repo: Option<String>,
    pub package: Option<String>,
    pub base_url: Option<String>,
    pub header_prefix: Option<String>,
    pub user_agent: Option<String>,
    pub webhooks: Option<bool>,
    pub tests: Option<bool>,
    pub round_trips: Option<bool>,
    pub timeout: Option<u64>,
    pub untagged_unions: Option<UntaggedUnions>,
    pub names: BTreeMap<String, String>,
    pub exclude: Vec<String>,
    pub context: BTreeMap<String, Value>,
    pub module: Option<String>,
    pub exports: Vec<String>,
    pub int64: Option<Int64>,
    pub validate_responses: Option<bool>,
    pub runtime: Option<Runtime>,
}

/// A language table: the settings every SDK takes, then the language's own.
macro_rules! language {
    ($name:ident, $package:literal { $($(#[$doc:meta])* $field:ident: $ty:ty),* $(,)? }) => {
        #[derive(Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            /// Output directory, relative to the repository the SDK lives in: the language's
            /// name, or the root of a repository of its own.
            path: Option<String>,
            /// `owner/name` of a GitHub repository to generate into, over the top-level `repo`.
            repo: Option<String>,
            #[doc = $package]
            package: Option<String>,
            /// API base URL this client defaults to, over the top-level one; none for `""`.
            base_url: Option<String>,
            /// Prefix of this SDK's own headers, over the top-level one.
            header_prefix: Option<String>,
            /// Prefix of this SDK's `User-Agent` header, over the top-level one.
            user_agent: Option<String>,
            /// Installs the Standard Webhooks signature verifier, over the top-level setting.
            webhooks: Option<bool>,
            /// `false` leaves out the tests generated with this SDK, over the top-level setting.
            tests: Option<bool>,
            /// Also generates the round trips of every model, over the top-level setting.
            round_trips: Option<bool>,
            /// Default request timeout in seconds, over the top-level one.
            timeout: Option<u64>,
            /// How unions decode objects that no rule tells apart, over the top-level setting.
            untagged_unions: Option<UntaggedUnions>,
            /// Method names by operation id, over the top-level `[methods]`.
            #[serde(default, rename = "methods")]
            names: BTreeMap<String, String>,
            /// Operation ids left out of this SDK only, on top of the top-level `exclude`.
            #[serde(default)]
            exclude: Vec<String>,
            /// Values exposed to templates as `sdk.*`, over the top-level `[context]`.
            #[serde(default)]
            context: BTreeMap<String, Value>,
            $($(#[$doc])* #[serde(default)] $field: $ty,)*
        }

        impl From<$name> for Target {
            fn from(t: $name) -> Self {
                Target {
                    path: t.path,
                    repo: t.repo,
                    package: t.package,
                    base_url: t.base_url,
                    header_prefix: t.header_prefix,
                    user_agent: t.user_agent,
                    webhooks: t.webhooks,
                    tests: t.tests,
                    round_trips: t.round_trips,
                    timeout: t.timeout,
                    untagged_unions: t.untagged_unions,
                    names: t.names,
                    exclude: t.exclude,
                    context: t.context,
                    $($field: t.$field.into(),)*
                    ..Target::default()
                }
            }
        }
    };
}

language!(Rust, "Crate name: the snake_case `name` by default." {});
language!(TypeScript, "npm package name: the kebab-case `name` by default." {
    /// Modules re-exported from the entry point.
    exports: Vec<String>,
    /// Type of int64 values.
    int64: Option<Int64>,
    /// `false` keeps response bodies as received, without checking them against their schema.
    validate_responses: Option<bool>,
    /// Where the SDK runs: `server` (Node.js, Deno, Bun, edge; the default), or `browser`, which
    /// sends no header a browser refuses or that widens CORS preflights (`User-Agent`, the
    /// request id and retry count).
    runtime: Option<Runtime>,
});
language!(Python, "Python package name: the snake_case `name` by default." {});
language!(Go, "Go package name: the snake_case `name` by default." {
    /// Module path: that of the repository and folder the SDK lives in by default.
    module: Option<String>,
});
language!(Java, "Java package: `com.{name}` by default." {});
language!(CSharp, "Root namespace and NuGet package: `name` by default." {});
language!(FSharp, "Root namespace and NuGet package: `name` by default." {});

fn target<'de, T, D>(d: D) -> Result<Option<Target>, D::Error>
where
    T: Deserialize<'de> + Into<Target>,
    D: serde::Deserializer<'de>,
{
    Ok(Some(T::deserialize(d)?.into()))
}

/// TypeScript type of int64 values.
#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Int64 {
    /// `number`, exact up to 2^53.
    #[default]
    Number,
    /// `bigint`.
    Bigint,
    /// `string`.
    String,
}

/// Where a TypeScript SDK runs.
#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Runtime {
    /// Node.js, Deno, Bun and edge runtimes, holding a secret credential.
    #[default]
    Server,
    /// Browsers, calling a browser-facing API with a publishable or short-lived credential.
    Browser,
}

/// How a union decodes an object when several variants are objects that neither a
/// discriminator nor the constants and required properties they declare tell apart.
#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum UntaggedUnions {
    /// Untyped JSON.
    Json,
    /// The variant whose required properties are all present and which knows the most
    /// properties, the first declared on ties.
    #[default]
    BestMatch,
}

/// How values of some `format`s are typed.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Types {
    /// `format: uuid` values: `uuid::Uuid`, `UUID`, `Guid`... (`typed`, the default), or
    /// strings, for an API whose "uuid" values are not all UUIDs, as one would fail decoding.
    pub uuid: Option<UuidType>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum UuidType {
    /// The language's UUID type, TypeScript's `string` aside.
    #[default]
    Typed,
    /// Strings.
    String,
}

/// How a list operation pages, as `x-pagination` on an operation or `[pagination]` in perseid.toml.
/// Exactly one of `cursor`, `page` or `offset` names the query parameter selecting the page;
/// response values are dotted paths of JSON property names. A perseid.toml rule without
/// `operations` uses `has_more`, `total_pages` and `total` only in responses that have them.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pagination {
    /// Query parameter taking the cursor of the page.
    pub cursor: Option<String>,
    /// Query parameter taking the page number.
    pub page: Option<String>,
    /// Query parameter taking the index of the first item.
    pub offset: Option<String>,
    /// The array of items: `data` by default, else the response's only array of objects.
    pub items: Option<String>,
    /// Cursor of the next page in the response.
    pub next_cursor: Option<String>,
    /// Field of the last item that is the next cursor, e.g. `id` for `starting_after`.
    pub item_cursor: Option<String>,
    /// With `item_cursor`, query parameter taking the cursor to list the items before, as
    /// Stripe's `ending_before`: a list started from it pages backwards, from the first item of
    /// each page. `ending_before` by default when `cursor` is `starting_after`.
    pub before: Option<String>,
    /// Boolean telling whether more pages follow.
    pub has_more: Option<String>,
    /// Number of pages.
    pub total_pages: Option<String>,
    /// Total number of items, for offset pagination.
    pub total: Option<String>,
    /// Number of the first page, 1 by default.
    pub first_page: Option<i64>,
    /// Optional integer query parameter taking the page size, kept on every page.
    pub limit: Option<String>,
    /// perseid.toml only: operations this rule must apply to, instead of every matching one.
    #[serde(default)]
    pub operations: Vec<String>,
}

/// One pagination rule, or several.
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
enum OneOrMany {
    One(Box<Pagination>),
    Many(Vec<Pagination>),
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Pagination>, D::Error> {
    use serde::de::Error;
    match toml::Value::deserialize(d)? {
        toml::Value::Array(many) => many
            .into_iter()
            .map(|one| one.try_into().map_err(D::Error::custom))
            .collect(),
        one => Ok(vec![one.try_into().map_err(D::Error::custom)?]),
    }
}

/// `name` as the UpperCamelCase identifier the client is named after, kept as written when it
/// already is one (`AcmeAPI`).
fn client_name<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let name = String::deserialize(d)?;
    crate::client_name::parse(&name).map_err(serde::de::Error::custom)
}

/// The JSON Schema of perseid.toml, for editors.
pub fn json_schema() -> String {
    let settings = schemars::r#gen::SchemaSettings::draft07().with(|s| {
        s.option_nullable = false;
        s.option_add_null_type = false;
    });
    let schema = settings.into_generator().into_root_schema_for::<Config>();
    serde_json::to_string_pretty(&schema).unwrap_or_default() + "\n"
}

pub struct Sdk<'a> {
    pub language: &'static str,
    /// The repository `repo` names, even when it's the one holding perseid.toml.
    pub repo: Option<String>,
    pub path: String,
    /// Lives in the repository holding perseid.toml: no `repo`, or that one.
    pub local: bool,
    target: &'a Target,
}

impl Sdk<'_> {
    /// The repository the SDK lives in, unless that's the one holding perseid.toml.
    pub fn remote(&self) -> Option<&str> {
        self.repo.as_deref().filter(|_| !self.local)
    }
}

/// Whether two `owner/name` repositories (or URLs ending with one) are the same, ignoring case.
pub fn same_repo(a: &str, b: &str) -> bool {
    let slug = |r: &str| {
        let r = r.trim_end_matches('/').trim_end_matches(".git");
        let mut parts = r.rsplit(['/', ':']);
        let name = parts.next().unwrap_or_default();
        format!("{}/{name}", parts.next().unwrap_or_default()).to_lowercase()
    };
    slug(a) == slug(b)
}

/// Where the spec is read from, as `spec` says.
#[derive(Debug, PartialEq, Eq)]
pub enum Source<'a> {
    File(&'a str),
    Url(&'a str),
}

impl Source<'_> {
    pub fn parse(spec: &str) -> Source<'_> {
        match spec.starts_with("http://") || spec.starts_with("https://") {
            true => Source::Url(spec),
            false => Source::File(spec),
        }
    }
}

static DEFAULT_TARGET: std::sync::LazyLock<Target> = std::sync::LazyLock::new(Target::default);

impl Config {
    pub fn load(path: &Path) -> Result<(Self, PathBuf)> {
        if !path.exists() {
            anyhow::bail!(
                "no {} in {} or its parents: run `perseid init` to create one",
                path.file_name().unwrap_or_default().to_string_lossy(),
                std::path::absolute(path)?
                    .parent()
                    .map_or_else(String::new, |p| p.display().to_string())
            );
        }
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let mut config = Self::parse(&text, &path.display().to_string())?;
        let root = std::path::absolute(path)?.parent().unwrap().to_owned();
        config.home = Home::of(&root);
        crate::targets::overlaps(&config).with_context(|| format!("in {}", path.display()))?;
        Ok((config, root))
    }

    /// `path` when it exists, else the closest file of the same name in a parent directory, up to
    /// the repository root: commands run from an SDK folder find perseid.toml.
    pub fn locate(path: &Path) -> PathBuf {
        if path.exists() || path.components().count() != 1 {
            return path.to_owned();
        }
        let Ok(start) = std::env::current_dir() else {
            return path.to_owned();
        };
        for dir in start.ancestors() {
            let candidate = dir.join(path);
            if candidate.exists() {
                return candidate;
            }
            if dir.join(".git").exists() {
                break;
            }
        }
        path.to_owned()
    }

    /// perseid.toml's `text`, read from `origin`.
    pub fn parse(text: &str, origin: &str) -> Result<Self> {
        let table: toml::Table =
            toml::from_str(text).with_context(|| format!("parsing {origin}"))?;
        removed_keys(&table).with_context(|| format!("in {origin}"))?;
        let config: Self = toml::from_str(text).with_context(|| format!("parsing {origin}"))?;
        config.validate().with_context(|| format!("in {origin}"))?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            !self.spec.starts_with("github:"),
            "`spec = \"{}\"`: perseid.toml no longer says where the spec comes from. Set `spec` to the file it reads (`openapi.json`), then run `npx perseid connect <this repository>` in the repository holding the spec",
            self.spec
        );
        self.listed()?;
        for (id, dotted) in &self.resources {
            if let Err(why) = crate::api::nesting::resource_path(dotted) {
                anyhow::bail!("[resources] `{id} = {dotted:?}`: `{dotted}` {why}");
            }
        }
        ensure!(
            !self.internal || self.only.is_empty(),
            "`only` lists every operation generated: `internal` can't add any, delete it"
        );
        for target in self.targets(&[])? {
            ensure!(
                target.after == After::Generate || self.release != Some(false),
                "[targets.{}] waits for the SDK releases (`after = \"{}\"`), which `release = false` leaves to you: set `after = \"generate\"`",
                target.name,
                target.after.name()
            );
        }
        for (name, table) in &self.targets {
            let after = match table.after {
                Some(After::Sdk(language)) => Some(language),
                _ => None,
            };
            for (key, language) in [("wraps", table.wraps), ("after", after)] {
                let Some(language) = language else { continue };
                ensure!(
                    self.sdks.contains(&language),
                    "[targets.{name}] `{key} = \"{}\"` names an SDK that `sdks` doesn't list",
                    language.name()
                );
            }
        }
        crate::targets::overlaps(self)
    }

    /// The `[targets]` named `selected`, or all of them.
    pub fn targets(&self, selected: &[String]) -> Result<Vec<crate::targets::Target>> {
        for name in selected {
            ensure!(
                self.targets.contains_key(name),
                "no [targets.{name}] in {FILE}"
            );
        }
        self.targets
            .iter()
            .filter(|(name, _)| selected.is_empty() || selected.contains(name))
            .map(|(name, table)| crate::targets::Target::of(name, table))
            .collect()
    }

    /// Whether a target waits for the SDK releases, which the release workflows then report.
    pub fn awaits_releases(&self) -> bool {
        (self.targets.values()).any(|t| t.after.unwrap_or_default() != After::Generate)
    }

    /// The repository the SDK release workflows report their releases to: the one holding
    /// perseid.toml, when a target waits for them.
    pub fn reports_to(&self) -> Option<&str> {
        self.home.repo().filter(|_| self.awaits_releases())
    }

    /// The language tables, checked against `sdks`.
    fn listed(&self) -> Result<()> {
        let tables: Vec<&str> = LANGUAGES
            .into_iter()
            .zip(self.tables())
            .filter_map(|(language, target)| target.as_ref().map(|_| language))
            .collect();
        if self.sdks.is_empty() {
            let example = match tables.is_empty() {
                true => "\"typescript\", \"python\"".to_owned(),
                false => tables
                    .iter()
                    .map(|t| format!("{t:?}"))
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            anyhow::bail!(
                "list the SDKs to generate: `sdks = [{example}]`, among {}",
                LANGUAGES.join(", ")
            );
        }
        for table in tables {
            ensure!(
                self.sdks.iter().any(|l| l.name() == table),
                "[{table}] configures an SDK that `sdks` doesn't list: add \"{table}\" to `sdks`, or delete [{table}]"
            );
        }
        Ok(())
    }

    fn tables(&self) -> [&Option<Target>; 7] {
        [
            &self.rust,
            &self.typescript,
            &self.python,
            &self.go,
            &self.java,
            &self.csharp,
            &self.fsharp,
        ]
    }

    pub fn overrides_dir(&self, root: &Path) -> PathBuf {
        root.join(self.overrides.as_deref().unwrap_or(".perseid"))
    }

    /// The filters of one SDK: the shared ones, plus the operations its target excludes.
    pub fn filters_for(&self, sdk: &Sdk) -> Filters {
        let mut filters = self.filters();
        filters.excluded.extend(sdk.target.exclude.iter().cloned());
        filters.reserved = crate::reserved::type_names(sdk.language, &self.name);
        filters.names.extend(sdk.target.names.clone());
        filters
    }

    pub fn filters(&self) -> Filters {
        Filters {
            include_mode: match (self.only.is_empty(), self.internal) {
                (false, _) => IncludeMode::OnlySpecified,
                (true, true) => IncludeMode::PublicAndInternal,
                (true, false) => IncludeMode::OnlyPublic,
            },
            excluded: self.exclude.iter().cloned().collect(),
            specified: self.only.iter().cloned().collect(),
            pagination: self.pagination.clone(),
            detect_pagination: self.detect_pagination != Some(false),
            reserved: BTreeSet::new(),
            names: self.names.clone(),
            resources: self.resources.clone(),
            models: self.models.clone(),
            uuid_strings: self.types.uuid == Some(UuidType::String),
        }
    }

    pub fn sdks(&self, selected: &[String]) -> Result<Vec<Sdk<'_>>> {
        for name in selected {
            ensure!(
                LANGUAGES.contains(&name.as_str()),
                "unknown language `{name}`"
            );
        }
        self.listed()?;
        let all: Vec<_> = LANGUAGES
            .into_iter()
            .zip(self.tables())
            .filter(|(language, _)| self.sdks.iter().any(|l| l.name() == *language))
            .map(|(language, target)| {
                let target = target.as_ref().unwrap_or(&DEFAULT_TARGET);
                let repo = target.repo.clone().or_else(|| {
                    let repo = self.repo.as_deref()?;
                    Some(repo.replace("{lang}", language))
                });
                let local = repo
                    .as_deref()
                    .is_none_or(|r| self.home.repo().is_some_and(|home| same_repo(r, home)));
                (language, target, repo, local)
            })
            .collect();
        let shared = |repo: &str| all.iter().filter(|a| a.2.as_deref() == Some(repo)).count() > 1;
        let sdks = all
            .iter()
            .filter(|(language, ..)| selected.is_empty() || selected.iter().any(|s| s == language))
            .map(|(language, target, repo, local)| Sdk {
                language,
                path: target.path.clone().unwrap_or_else(|| match repo {
                    Some(repo) if !local && !shared(repo) => ".".into(),
                    _ => (*language).into(),
                }),
                repo: repo.clone(),
                local: *local,
                target,
            })
            .collect::<Vec<_>>();
        ensure!(
            !sdks.is_empty(),
            "nothing to generate: `sdks` lists none of {}",
            selected.join(", ")
        );
        Ok(sdks)
    }

    pub fn source(&self) -> Source<'_> {
        Source::parse(&self.spec)
    }

    /// The web URL of the repository `sdk` lives in, and its folder there (`.` at the top).
    pub fn repository(&self, sdk: &Sdk) -> Option<(String, String)> {
        if let Some(repo) = sdk.remote() {
            return Some((format!("https://github.com/{repo}"), sdk.path.clone()));
        }
        let url = self.package.repository.clone().or(self.home.url.clone())?;
        let path = match (self.home.dir.as_str(), sdk.path.as_str()) {
            ("", path) => path.to_owned(),
            (dir, ".") => dir.to_owned(),
            (dir, path) => format!("{dir}/{path}"),
        };
        Some((url, path))
    }

    /// The Go module path: `[go] module`, or the repository and folder the SDK lives in.
    pub fn go_module(&self, sdk: &Sdk) -> Option<String> {
        if let Some(module) = &sdk.target.module {
            return Some(module.clone());
        }
        let (url, path) = self.repository(sdk)?;
        let url = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
        let base = url.trim_end_matches('/').trim_end_matches(".git");
        Some(match path.trim_start_matches("./") {
            "." | "" => base.to_owned(),
            path => format!("{base}/{path}"),
        })
    }

    /// The `package` of `sdk`, else the one its language names after `name`.
    pub fn package(&self, sdk: &Sdk) -> String {
        let snake = self.name.to_snake_case();
        sdk.target
            .package
            .clone()
            .unwrap_or_else(|| match sdk.language {
                "java" => format!("com.{}", snake.replace('_', "")),
                "typescript" => self.name.to_kebab_case(),
                "csharp" | "fsharp" => self.name.clone(),
                "go" => snake.replace('_', ""),
                _ => snake,
            })
    }

    /// Defaults `base_url` to the spec's first absolute server, the one `perseid init` writes,
    /// and fills `{info.version}` into `headers`.
    pub fn defaults_from_spec(&mut self, spec: &str) -> anyhow::Result<()> {
        #[derive(Deserialize)]
        struct Doc {
            #[serde(default)]
            servers: Value,
            #[serde(default)]
            info: Value,
        }
        let doc = serde_json::from_str::<Doc>(spec).ok();
        if self.base_url.is_none() {
            self.base_url = doc
                .as_ref()
                .and_then(|d| crate::spec::server_url(&d.servers));
        }
        let version = doc.as_ref().and_then(|d| d.info.get("version")?.as_str());
        for (name, value) in &mut self.headers {
            if value.contains("{info.version}") {
                let version = version.with_context(|| {
                    format!("header `{name}` uses `{{info.version}}`, but the spec has no `info.version`")
                })?;
                *value = value.replace("{info.version}", version);
            }
            ensure!(
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)),
                "`{name}` in [headers] is not a valid header name"
            );
            ensure!(
                value
                    .bytes()
                    .all(|b| (b' '..=b'~').contains(&b) && b != b'"' && b != b'\\'),
                "the value of `{name}` in [headers] must be printable ASCII without quotes or backslashes"
            );
        }
        Ok(())
    }

    /// `headers` as a literal of `language`'s runtime.
    fn headers_literal(&self, language: &str) -> String {
        let pairs = self.headers.iter();
        let quoted = |s: &str| format!("\"{s}\"");
        match language {
            "typescript" | "python" => {
                let entries: Vec<String> = pairs
                    .map(|(n, v)| format!("{}: {}", quoted(&n.to_lowercase()), quoted(v)))
                    .collect();
                format!("{{{}}}", entries.join(", "))
            }
            "rust" => {
                let entries: Vec<String> = pairs
                    .map(|(n, v)| format!("({}, {})", quoted(&n.to_lowercase()), quoted(v)))
                    .collect();
                format!("&[{}]", entries.join(", "))
            }
            "go" => {
                let entries: Vec<String> = pairs
                    .map(|(n, v)| format!("{{{}, {}}}", quoted(n), quoted(v)))
                    .collect();
                format!("[][2]string{{{}}}", entries.join(", "))
            }
            "java" => {
                let entries: Vec<String> = pairs
                    .map(|(n, v)| format!("Map.entry({}, {})", quoted(n), quoted(v)))
                    .collect();
                format!("Map.ofEntries({})", entries.join(", "))
            }
            "csharp" if self.headers.is_empty() => {
                "Array.Empty<(string Name, string Value)>()".to_owned()
            }
            "csharp" => {
                let entries: Vec<String> = pairs
                    .map(|(n, v)| format!("({}, {})", quoted(n), quoted(v)))
                    .collect();
                format!(
                    "new (string Name, string Value)[] {{ {} }}",
                    entries.join(", ")
                )
            }
            "fsharp" => {
                let entries: Vec<String> = pairs
                    .map(|(n, v)| format!("({}, {})", quoted(n), quoted(v)))
                    .collect();
                format!("[ {} ]", entries.join("; "))
            }
            _ => String::new(),
        }
    }

    /// Values exposed to templates as `sdk`, for an SDK checked out at `dir`.
    pub fn context(&self, sdk: &Sdk, dir: &Path) -> Value {
        let (language, target) = (sdk.language, sdk.target);
        let snake = self.name.to_snake_case();
        let kebab = self.name.to_kebab_case();
        let package = self.package(sdk);
        let version = manifest_version(dir)
            .or_else(|| released_version(dir, &sdk.path))
            .unwrap_or_else(|| "0.1.0".into());
        let pick = |own: &Option<String>, shared: &Option<String>, default: &str| {
            own.clone()
                .or_else(|| shared.clone())
                .unwrap_or_else(|| default.into())
        };
        let base_url = pick(&target.base_url, &self.base_url, "");
        let mut context = json!({
            "client_name": self.name,
            "package_name": if language == "typescript" { &snake } else { &package },
            "rust_crate": if language == "rust" { package.replace('-', "_") } else { snake.clone() },
            "java_package": if language == "java" { package.clone() } else { format!("com.{snake}") },
            "npm_package": if language == "typescript" { &package } else { &kebab },
            "go_module": self
                .go_module(sdk)
                .map(|module| go_major_module(&module, &version, self.major_release, dir))
                .unwrap_or_else(|| kebab.clone()),
            "default_base_url": base_url,
            "has_default_base_url": !base_url.is_empty(),
            "user_agent_prefix": pick(&target.user_agent, &self.user_agent, &kebab),
            "header_prefix": pick(&target.header_prefix, &self.header_prefix, &kebab),
            "idempotency_keys": self.idempotency_keys.unwrap_or(false),
            "headers": self.headers,
            "fixed_headers": self.headers_literal(language),
            "env_prefix": self.name.to_shouty_snake_case(),
            "webhooks": target.webhooks.or(self.webhooks).unwrap_or(false),
            "tests": target.tests.or(self.tests).unwrap_or(true),
            "round_trips": target.round_trips.or(self.round_trips).unwrap_or(false),
            "int64": match target.int64.unwrap_or_default() {
                Int64::Number => "number",
                Int64::Bigint => "bigint",
                Int64::String => "string",
            },
            "validate_responses": target.validate_responses.unwrap_or(true),
            "browser": target.runtime.unwrap_or_default() == Runtime::Browser,
            "version": version,
            "extra_exports": target.exports,
            "timeout": target.timeout.or(self.timeout).unwrap_or(60),
            "untagged_unions": match target.untagged_unions.or(self.untagged_unions).unwrap_or_default() {
                UntaggedUnions::Json => "json",
                UntaggedUnions::BestMatch => "best-match",
            },
            "license": self.package.license,
            "repository": self.repository(sdk).map(|(url, _)| url),
            "homepage": self.package.homepage,
            "description": self.package.description.clone().unwrap_or_else(|| format!("{} API client", self.name)),
            "authors": self.package.authors,
        });
        let map = context.as_object_mut().unwrap();
        if language == "java" {
            map.insert(
                "java_internal_package".into(),
                format!("{package}.internal").into(),
            );
        }
        map.extend(self.context.clone());
        map.extend(target.context.clone());
        context
    }
}

const CONNECT: &str = "was removed: the repository holding the spec pushes it with `npx perseid connect <owner/sdks-repository>`, which writes its workflow";

/// Keys of earlier versions, and what replaces them.
const OUTDATED: [(&str, &str); 22] = [
    ("package", "was renamed: name the table `[metadata]`"),
    ("names", "was renamed `methods`"),
    (
        "method_names",
        "was removed (methods are named after their resource; `[methods]` renames one): delete it",
    ),
    (
        "typed_unions",
        "was removed (unions are always typed): delete it",
    ),
    (
        "patch_nullable",
        "was removed (nullable optional PATCH fields can always be cleared): delete it",
    ),
    (
        "initialisms",
        "was removed (Go names always spell initialisms the Go way): delete it",
    ),
    (
        "edition",
        "was removed (Java SDKs always have edition 2's API): delete it",
    ),
    (
        "version",
        "was removed (each SDK's package manifest owns its version, which release-please bumps): delete it",
    ),
    ("push", CONNECT),
    ("push_spec", CONNECT),
    ("sdks_repo", CONNECT),
    ("push_on", CONNECT),
    ("push_tags", CONNECT),
    ("generate", CONNECT),
    (
        "include",
        "was removed: `internal = true` also generates x-internal operations, `only = [...]` lists the operations to generate",
    ),
    ("description", "moved to the [metadata] table"),
    ("license", "moved to the [metadata] table"),
    ("homepage", "moved to the [metadata] table"),
    ("repository", "moved to the [metadata] table"),
    ("authors", "moved to the [metadata] table"),
    ("int64", "is only supported in [typescript]"),
    (
        "flat_unions",
        "was removed: Python unions are the union of their variant models whenever they can be",
    ),
];

fn removed_keys(table: &toml::Table) -> Result<()> {
    let tables = std::iter::once(("", table)).chain(
        LANGUAGES
            .into_iter()
            .filter_map(|l| Some((l, table.get(l)?.as_table()?))),
    );
    for (language, table) in tables {
        for (key, why) in OUTDATED {
            let own = matches!((language, key), ("typescript", "int64"))
                || !language.is_empty() && (why == CONNECT || key == "package");
            if table.contains_key(key) && !own {
                let at = match language {
                    "" => String::new(),
                    language => format!("[{language}] "),
                };
                anyhow::bail!("{at}`{key}` {why}");
            }
        }
    }
    Ok(())
}

/// The SDK's own package manifest owns its version, so release tooling keeps working.
pub(crate) fn manifest_version(dir: &Path) -> Option<String> {
    let read = |file: &str| std::fs::read_to_string(dir.join(file)).ok();
    if let Some(json) = read("package.json") {
        let value: Value = serde_json::from_str(&json).ok()?;
        return value["version"].as_str().map(str::to_owned);
    }
    for (file, table) in [("Cargo.toml", "package"), ("pyproject.toml", "project")] {
        if let Some(text) = read(file) {
            let value: toml::Value = toml::from_str(&text).ok()?;
            return value
                .get(table)?
                .get("version")?
                .as_str()
                .map(str::to_owned);
        }
    }
    if let Some(properties) = read("gradle.properties") {
        let version = properties.lines().find_map(|l| {
            let (key, value) = l.split_once('=')?;
            ["VERSION_NAME", "version"]
                .contains(&key.trim())
                .then(|| value.trim().to_owned())
        });
        if version.is_some() {
            return version;
        }
    }
    if let Some(version) = csproj_version(dir) {
        return Some(version);
    }
    if let Some(go) = read("version.go") {
        return go.lines().find_map(|l| {
            let value = l.trim().strip_prefix("const Version = ")?;
            Some(value.split('"').nth(1)?.to_owned())
        });
    }
    read("version.txt").map(|v| v.trim().to_owned())
}

/// `module` with the `/vN` suffix Go requires from major version 2: that of the SDK's `version`,
/// or of the next one with `major_release`, and never below the one its go.mod in `dir` has.
fn go_major_module(module: &str, version: &str, major_release: bool, dir: &Path) -> String {
    let (base, own) = split_major(module);
    let current: u64 = version
        .split('.')
        .next()
        .and_then(|m| m.parse().ok())
        .unwrap_or(0);
    let next = match major_release && current >= 1 {
        true => current + 1,
        false => current,
    };
    let declared = std::fs::read_to_string(dir.join("go.mod"))
        .ok()
        .and_then(|text| {
            let line = text.lines().find_map(|l| l.strip_prefix("module "))?;
            Some(split_major(line.trim()).1)
        });
    match own.max(next).max(declared.unwrap_or(0)) {
        major if major >= 2 => format!("{base}/v{major}"),
        _ => base.to_owned(),
    }
}

/// A module path without its `/vN` major suffix, and N (0 without one).
pub(crate) fn split_major(module: &str) -> (&str, u64) {
    match module.rsplit_once("/v") {
        Some((base, n)) if !n.starts_with('0') => match n.parse::<u64>() {
            Ok(major) if major >= 2 => (base, major),
            _ => (module, 0),
        },
        _ => (module, 0),
    }
}

/// The version `.release-please-manifest.json` holds for the SDK at `path` of the checkout it is
/// at `dir` of: that of an SDK whose old manifest was deleted to regenerate it.
fn released_version(dir: &Path, path: &str) -> Option<String> {
    let path = path.trim_start_matches("./").trim_end_matches('/');
    let (top, key) = match path {
        "" | "." => (dir, "."),
        path => {
            let depth = Path::new(path).components().count();
            (
                dir.ends_with(path).then(|| dir.ancestors().nth(depth))??,
                path,
            )
        }
    };
    let text = std::fs::read_to_string(top.join(".release-please-manifest.json")).ok()?;
    let manifest: Value = serde_json::from_str(&text).ok()?;
    manifest[key].as_str().map(str::to_owned)
}

/// `<Version>` of the first `.csproj` or `.fsproj` in `dir` or one level below, as `perseid
/// generate` lays out .NET SDKs.
fn csproj_version(dir: &Path) -> Option<String> {
    let entries = |dir: &Path| {
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.path()))
            .collect();
        paths.sort();
        paths
    };
    let top = entries(dir);
    let nested = top.iter().filter(|p| p.is_dir()).flat_map(|d| entries(d));
    top.iter()
        .cloned()
        .chain(nested)
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e == "csproj" || e == "fsproj")
        })
        .find_map(|project| {
            let text = std::fs::read_to_string(project).ok()?;
            let start = text.find("<Version>")? + "<Version>".len();
            let end = start + text[start..].find("</Version>")?;
            Some(text[start..end].trim().to_owned())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_modules_take_the_major_suffix_from_version_2() {
        let dir = tempfile::tempdir().unwrap();
        let module =
            |m: &str, version: &str, major: bool| go_major_module(m, version, major, dir.path());
        assert_eq!(module("github.com/a/b", "0.4.0", true), "github.com/a/b");
        assert_eq!(module("github.com/a/b", "1.3.0", false), "github.com/a/b");
        assert_eq!(module("github.com/a/b", "1.3.0", true), "github.com/a/b/v2");
        assert_eq!(module("github.com/a/b", "2.1.0", true), "github.com/a/b/v3");
        assert_eq!(
            module("github.com/a/b/v3", "1.0.0", false),
            "github.com/a/b/v3"
        );
        assert_eq!(module("github.com/a/v1", "1.0.0", false), "github.com/a/v1");
        std::fs::write(dir.path().join("go.mod"), "module github.com/a/b/v2\n").unwrap();
        assert_eq!(
            module("github.com/a/b", "1.3.0", false),
            "github.com/a/b/v2"
        );
    }

    fn context(toml: &str, language: &str) -> Value {
        let config: Config = toml::from_str(toml).unwrap();
        let sdk = config.sdks(&[language.to_owned()]).unwrap().remove(0);
        config.context(&sdk, Path::new("/nonexistent"))
    }

    #[test]
    fn timeout_and_package_metadata_reach_templates() {
        let toml = "spec = \"s\"\nname = \"Acme\"\nsdks = [\"rust\", \"go\"]\ntimeout = 15\n[metadata]\nlicense = \"MIT\"\n\
                    authors = [\"A <a@x.dev>\"]\n[go]\ntimeout = 30\n[rust]\n";
        let go = context(toml, "go");
        assert_eq!(
            (go["timeout"].clone(), go["license"].clone()),
            (json!(30), json!("MIT"))
        );
        let rust = context(toml, "rust");
        assert_eq!(rust["timeout"], 15);
        assert_eq!(rust["authors"], json!(["A <a@x.dev>"]));
        assert_eq!(rust["description"], "Acme API client");
        assert_eq!(
            context("name = \"Acme\"\nsdks = [\"rust\"]\n", "rust")["timeout"],
            60
        );
    }

    #[test]
    fn sdks_without_a_manifest_keep_the_version_release_please_released() {
        let repo = tempfile::tempdir().unwrap();
        std::fs::create_dir(repo.path().join("typescript")).unwrap();
        let manifest = r#"{ ".": "4.2.0", "typescript": "1.3.0" }"#;
        std::fs::write(repo.path().join(".release-please-manifest.json"), manifest).unwrap();
        assert_eq!(released_version(repo.path(), ".").as_deref(), Some("4.2.0"));
        let typescript = repo.path().join("typescript");
        assert_eq!(
            released_version(&typescript, "typescript").as_deref(),
            Some("1.3.0")
        );
        let preview = repo.path().join("out/typescript");
        std::fs::create_dir_all(&preview).unwrap();
        assert_eq!(released_version(&preview, "."), None);
        std::fs::write(typescript.join("package.json"), r#"{ "version": "1.4.0" }"#).unwrap();
        assert_eq!(manifest_version(&typescript).as_deref(), Some("1.4.0"));
        let go = repo.path().join("go");
        assert_eq!(released_version(&go, "go"), None);
    }

    fn layout(toml: &str) -> Vec<(String, Option<String>, String)> {
        let config: Config = toml::from_str(toml).unwrap();
        let sdks = config.sdks(&[]).unwrap();
        sdks.iter()
            .map(|s| (s.language.to_owned(), s.repo.clone(), s.path.clone()))
            .collect()
    }

    #[test]
    fn a_repo_pattern_gives_each_sdk_its_own_repository() {
        let toml = "name = \"Acme\"\nsdks = [\"typescript\", \"csharp\", \"go\"]\n\
                    repo = \"acme/api-{lang}\"\n[typescript]\nrepo = \"acme/api-node\"\n";
        let repo = |r: &str| Some(r.to_owned());
        assert_eq!(
            layout(toml),
            [
                ("typescript".into(), repo("acme/api-node"), ".".into()),
                ("go".into(), repo("acme/api-go"), ".".into()),
                ("csharp".into(), repo("acme/api-csharp"), ".".into()),
            ]
        );
        let config: Config = toml::from_str(toml).unwrap();
        let go = config.sdks(&["go".into()]).unwrap().remove(0);
        let module = config.context(&go, Path::new("/nonexistent"))["go_module"].clone();
        assert_eq!(module, "github.com/acme/api-go");
    }

    #[test]
    fn the_go_module_follows_the_repository_holding_the_sdk() {
        let context = |toml: &str, origin: Option<&str>| {
            let mut config: Config = toml::from_str(toml).unwrap();
            config.home.url = origin.map(str::to_owned);
            let go = config.sdks(&[]).unwrap().remove(0);
            let context = config.context(&go, Path::new("/nonexistent"));
            (context["go_module"].clone(), context["repository"].clone())
        };
        let local = "name = \"Acme\"\nsdks = [\"go\"]\n";
        assert_eq!(context(local, None), (json!("acme"), Value::Null));
        assert_eq!(
            context(local, Some("https://github.com/acme/api")),
            (
                json!("github.com/acme/api/go"),
                json!("https://github.com/acme/api")
            )
        );
        let own = "name = \"Acme\"\nsdks = [\"go\"]\n[go]\nrepo = \"acme/acme-go\"\n";
        assert_eq!(
            context(own, Some("https://github.com/acme/api")),
            (
                json!("github.com/acme/acme-go"),
                json!("https://github.com/acme/acme-go")
            )
        );
    }

    #[test]
    fn a_shared_repo_holds_each_sdk_in_a_folder_unless_overridden() {
        let toml = "spec = \"s\"\nname = \"Acme\"\nsdks = [\"rust\", \"typescript\", \"python\", \"go\"]\nrepo = \"acme/sdks\"\n\
                    [typescript]\nrepo = \"acme/js\"\n[rust]\npath = \"crates/acme\"\n";
        let repo = |r: &str| Some(r.to_owned());
        assert_eq!(
            layout(toml),
            [
                ("rust".into(), repo("acme/sdks"), "crates/acme".into()),
                ("typescript".into(), repo("acme/js"), ".".into()),
                ("python".into(), repo("acme/sdks"), "python".into()),
                ("go".into(), repo("acme/sdks"), "go".into()),
            ]
        );
        let config: Config = toml::from_str(toml).unwrap();
        let go = config.sdks(&["go".into()]).unwrap().remove(0);
        let module = config.context(&go, Path::new("/nonexistent"))["go_module"].clone();
        assert_eq!(module, "github.com/acme/sdks/go");
        assert_eq!(
            layout("name = \"Acme\"\nsdks = [\"rust\"]\n"),
            [("rust".into(), None, "rust".into())]
        );
    }

    #[test]
    fn sdks_in_the_repository_holding_perseid_toml_are_local() {
        let toml = "name = \"Acme\"\nsdks = [\"go\", \"rust\"]\n[go]\nrepo = \"Acme/SDKs\"\n\
                    [rust]\nrepo = \"acme/rust\"\n";
        let mut config: Config = toml::from_str(toml).unwrap();
        config.home.url = Some("https://github.com/acme/sdks".into());
        let sdks = config.sdks(&[]).unwrap();
        assert_eq!(
            sdks.iter()
                .map(|s| (s.language, s.remote(), s.path.clone()))
                .collect::<Vec<_>>(),
            [
                ("rust", Some("acme/rust"), ".".into()),
                ("go", None, "go".into())
            ]
        );
        let go = config.context(&sdks[1], Path::new("/nonexistent"));
        assert_eq!(go["go_module"], "github.com/acme/sdks/go");
        assert_eq!(go["repository"], "https://github.com/acme/sdks");
        assert!(same_repo("https://github.com/acme/sdks.git", "ACME/sdks"));
        assert!(!same_repo("acme/sdks", "other/sdks"));
    }

    #[test]
    fn specs_are_read_from_a_file_or_a_url() {
        assert_eq!(
            Source::parse("api/openapi.yaml"),
            Source::File("api/openapi.yaml")
        );
        assert_eq!(
            Source::parse("https://acme.dev/openapi.json"),
            Source::Url("https://acme.dev/openapi.json")
        );
        let config = load("name = \"A\"\nsdks = [\"go\"]\n").unwrap();
        assert_eq!(config.spec, "openapi.json");
        let error = format!(
            "{:#}",
            load("spec = \"github:a/api/openapi.json\"\nname = \"A\"\nsdks = [\"go\"]\n")
                .err()
                .unwrap()
        );
        assert!(error.contains("perseid connect"), "{error}");
    }

    #[test]
    fn resources_are_dotted_snake_case_paths_three_deep_at_most() {
        let config =
            |path: &str| format!("name = \"A\"\nsdks = [\"go\"]\n[resources]\nop = \"{path}\"\n");
        assert!(load(&config("workspaces")).is_ok());
        assert!(load(&config("admin.audit.logs")).is_ok());
        assert!(load(&config("v2_admin.users")).is_ok());
        let error = |path: &str| format!("{:#}", load(&config(path)).err().unwrap());
        assert!(
            error("a.b.c.d").contains("[resources] `op = \"a.b.c.d\"`: `a.b.c.d` nests 4 resources, perseid nests 3 at most"),
            "{}",
            error("a.b.c.d")
        );
        for bad in [
            "Workspaces",
            "workspaces.Peers",
            "workspaces..peers",
            "work-spaces",
            "_x",
            "x_",
            "1x",
        ] {
            assert!(
                error(bad).contains("is not a snake_case name"),
                "{bad}: {}",
                error(bad)
            );
        }
        assert!(
            error("schools.client").contains("`client` is a member of the generated resources")
        );
        assert!(load(&config("client")).is_ok());
    }

    #[test]
    fn sdks_are_listed_and_tables_only_override_them() {
        let error = |toml: &str| format!("{:#}", load(toml).err().unwrap());
        assert!(
            error("name = \"A\"\n[go]\n").contains("list the SDKs to generate: `sdks = [\"go\"]`")
        );
        assert!(
            error("name = \"A\"\nsdks = [\"rust\"]\n[go]\n")
                .contains("[go] configures an SDK that `sdks` doesn't list")
        );
        assert!(error("name = \"A\"\nsdks = [\"node\"]\n").contains("unknown variant"));
    }

    #[test]
    fn name_overrides_are_per_language() {
        let toml = "name = \"Acme\"\nsdks = [\"rust\", \"go\"]\n\
                    [methods]\na = \"x\"\n[go]\nmethods = { a = \"y\" }\n";
        let config: Config = toml::from_str(toml).unwrap();
        let sdks = config.sdks(&[]).unwrap();
        assert_eq!(config.filters_for(&sdks[0]).names["a"], "x");
        assert_eq!(config.filters_for(&sdks[1]).names["a"], "y");
    }

    #[test]
    fn removed_keys_say_what_to_do() {
        let error = |toml: &str| {
            removed_keys(&toml.parse().unwrap())
                .unwrap_err()
                .to_string()
        };
        assert!(error("method_names = \"resource\"").contains("`method_names` was removed"));
        let java = error("[java]\nedition = 2");
        assert!(
            java.contains("[java] `edition`") && java.contains("delete it"),
            "{java}"
        );
        assert!(removed_keys(&"[go]\nmodule = \"m\"".parse().unwrap()).is_ok());
        assert!(error("[package]\nlicense = \"MIT\"").contains("`[metadata]`"));
        assert!(
            error("[go]\nnames = { a = \"b\" }").contains("[go] `names` was renamed `methods`")
        );
        assert!(removed_keys(&"[typescript]\npackage = \"@acme/sdk\"".parse().unwrap()).is_ok());
        for key in ["push_spec", "push_on", "generate"] {
            let error = error(&format!("{key} = \"x\""));
            assert_eq!(error, format!("`{key}` {CONNECT}"));
        }
        assert!(error("[push]\nto = \"acme/sdks\"").starts_with("`push` was removed"));
        assert_eq!(
            error("repository = \"https://github.com/acme/api\""),
            "`repository` moved to the [metadata] table"
        );
        assert!(error("include = \"public-and-internal\"").contains("`internal = true`"));
        assert!(error("[rust]\nversion = \"1.0.0\"").starts_with("[rust] `version` was removed"));
        assert!(error("[python]\nflat_unions = true").contains("`flat_unions` was removed"));
        let own = "[typescript]\nint64 = \"bigint\"\n";
        assert!(removed_keys(&own.parse().unwrap()).is_ok());
    }

    fn load(toml: &str) -> Result<Config> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(FILE);
        std::fs::write(&path, toml)?;
        Ok(Config::load(&path)?.0)
    }

    #[test]
    fn names_in_any_case_are_upper_camel_case() {
        for (name, client) in [
            ("acme-api", "AcmeApi"),
            ("acme_api", "AcmeApi"),
            ("Acme API", "AcmeApi"),
            ("AcmeAPI", "AcmeAPI"),
            ("Meteroid", "Meteroid"),
        ] {
            let config = load(&format!("name = \"{name}\"\nsdks = [\"go\"]\n")).unwrap();
            assert_eq!(config.name, client);
        }
        let toml = "name = \"acme api\"\nsdks = [\"typescript\", \"python\"]\n";
        let typescript = context(toml, "typescript");
        assert_eq!(typescript["npm_package"], "acme-api");
        assert_eq!(context(toml, "python")["package_name"], "acme_api");
        let rust = context(
            "name = \"acme\"\nsdks = [\"rust\"]\n[rust]\npackage = \"acme-rs\"\n",
            "rust",
        );
        assert_eq!(
            (&rust["package_name"], &rust["rust_crate"]),
            (&"acme-rs".into(), &"acme_rs".into())
        );
        let error = load("spec = \"s\"\nname = \"3d API\"\n").err().unwrap();
        assert!(
            format!("{error:#}").contains("must start with a letter"),
            "{error:#}"
        );
    }

    #[test]
    fn filters_keep_public_operations_unless_told_otherwise() {
        let filters = |toml: &str| {
            let config = load(&format!("name = \"A\"\nsdks = [\"go\"]\n{toml}")).unwrap();
            config.filters().include_mode
        };
        assert!(matches!(filters(""), IncludeMode::OnlyPublic));
        assert!(matches!(
            filters("internal = true"),
            IncludeMode::PublicAndInternal
        ));
        assert!(matches!(
            filters("only = [\"a\"]"),
            IncludeMode::OnlySpecified
        ));
        let error = load("name = \"A\"\nsdks = [\"go\"]\ninternal = true\nonly = [\"a\"]\n");
        assert!(format!("{:#}", error.err().unwrap()).contains("`internal` can't add any"));
    }

    #[test]
    fn env_prefix_is_the_shouty_name_unless_the_context_sets_it() {
        let toml = "name = \"Real World\"\nsdks = [\"go\"]\n";
        assert_eq!(context(toml, "go")["env_prefix"], "REAL_WORLD");
        let toml = format!("{toml}[context]\nenv_prefix = \"RW\"\n");
        assert_eq!(context(&toml, "go")["env_prefix"], "RW");
    }

    #[test]
    fn base_url_is_empty_unless_configured() {
        let toml = "name = \"A\"\nsdks = [\"go\"]\n";
        assert_eq!(context(toml, "go")["has_default_base_url"], false);
        assert_eq!(context(toml, "go")["default_base_url"], "");
        let toml = format!("base_url = \"https://a.test\"\n{toml}");
        assert_eq!(context(&toml, "go")["has_default_base_url"], true);
        assert_eq!(context(&toml, "go")["default_base_url"], "https://a.test");
    }

    #[test]
    fn base_url_defaults_to_the_spec_s_first_absolute_server() {
        let base_url = |toml: &str, spec: &str| {
            let mut config: Config = toml::from_str(toml).unwrap();
            config.defaults_from_spec(spec).unwrap();
            let sdk = config.sdks(&[]).unwrap().remove(0);
            let context = config.context(&sdk, Path::new("/nonexistent"));
            let url = context["default_base_url"].as_str().unwrap().to_owned();
            assert_eq!(context["has_default_base_url"], !url.is_empty());
            url
        };
        let toml = "name = \"A\"\nsdks = [\"python\"]\n";
        let spec = r#"{"servers": [{"url": "https://{env}.a.test/v1/", "variables": {"env": {"default": "api"}}}, {"url": "https://b.test"}]}"#;
        assert_eq!(base_url(toml, spec), "https://api.a.test/v1");
        let top = format!("base_url = \"https://own.test\"\n{toml}");
        assert_eq!(base_url(&top, spec), "https://own.test");
        let table = format!("{toml}[python]\nbase_url = \"https://py.test\"\n");
        assert_eq!(base_url(&table, spec), "https://py.test");
        let none = format!("base_url = \"\"\n{toml}");
        assert_eq!(base_url(&none, spec), "");
        let none_here = format!("{toml}[python]\nbase_url = \"\"\n");
        assert_eq!(base_url(&none_here, spec), "");
        assert_eq!(base_url(toml, r#"{"servers": [{"url": "/v1"}]}"#), "");
        assert_eq!(base_url(toml, r#"{"openapi": "3.0.3"}"#), "");
    }

    #[test]
    fn language_keys_belong_to_their_table() {
        let toml =
            "name = \"A\"\nsdks = [\"typescript\", \"python\"]\n[typescript]\nint64 = \"bigint\"\n";
        assert_eq!(context(toml, "typescript")["int64"], "bigint");
        assert_eq!(context(toml, "typescript")["validate_responses"], true);
        let lenient =
            "name = \"A\"\nsdks = [\"typescript\"]\n[typescript]\nvalidate_responses = false\n";
        assert_eq!(context(lenient, "typescript")["validate_responses"], false);
        assert!(load("name = \"A\"\nsdks = [\"go\"]\n[go]\nvalidate_responses = false\n").is_err());
        assert_eq!(context(toml, "typescript")["browser"], false);
        let browser =
            "name = \"A\"\nsdks = [\"typescript\"]\n[typescript]\nruntime = \"browser\"\n";
        assert_eq!(context(browser, "typescript")["browser"], true);
        assert!(load("name = \"A\"\nsdks = [\"go\"]\n[go]\nruntime = \"browser\"\n").is_err());
        assert!(
            load("name = \"A\"\nsdks = [\"typescript\"]\n[typescript]\nint64 = \"long\"\n")
                .is_err()
        );
        assert!(load("name = \"A\"\nsdks = [\"java\"]\n[java]\nmodule = \"m\"\n").is_err());
    }

    #[test]
    fn the_committed_json_schema_is_current() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("perseid.schema.json");
        let schema = json_schema();
        if std::env::var_os("PERSEID_WRITE_SCHEMA").is_some() {
            std::fs::write(&path, &schema).unwrap();
        }
        let committed = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            committed == schema,
            "perseid.schema.json is stale: run `cargo run -- schema > perseid.schema.json`"
        );
        let schema: Value = serde_json::from_str(&schema).unwrap();
        assert_eq!(schema["$schema"], "http://json-schema.org/draft-07/schema#");
        assert_eq!(schema["additionalProperties"], false);
        let typescript = &schema["definitions"]["TypeScript"];
        assert_eq!(typescript["additionalProperties"], false);
        assert!(typescript["properties"]["int64"].is_object());
        assert!(schema["definitions"]["Rust"]["properties"]["int64"].is_null());
    }
}
