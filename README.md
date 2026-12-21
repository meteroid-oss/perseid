# perseid

**Idiomatic SDKs, a CLI, an MCP server and API docs, from your OpenAPI spec, always in sync.**

<p align="center">
  <a href="https://github.com/meteroid-oss/perseid/releases"><img src="https://img.shields.io/github/v/release/meteroid-oss/perseid" alt="Release"></a>
  <a href="https://www.npmjs.com/package/perseid"><img src="https://img.shields.io/npm/v/perseid" alt="npm"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/meteroid-oss/perseid" alt="License: Apache-2.0"></a>
  <a href="https://github.com/meteroid-oss/perseid/stargazers"><img src="https://img.shields.io/github/stars/meteroid-oss/perseid" alt="Stars"></a>
</p>


perseid turns an OpenAPI or Swagger spec into SDKs in Rust, TypeScript, Python, Go, Java, C# and F#.
From the same spec it also builds a command line, an MCP server for AI agents and an API reference
site. When the spec changes, a GitHub Action regenerates them all, opens a pull request, and
publishes them to npm, PyPI, crates.io, Maven Central, NuGet and the Go proxy once you merge.

It is one static binary, run in your CI, under Apache-2.0. No account, no subscription, no price
per SDK or per endpoint: a self-hosted alternative to Stainless, Speakeasy and Fern.


<p align="center"><img src=".github/cover.svg" alt="perseid: OpenAPI in, idiomatic SDKs out" width="100%"></p>





> **Coming from Stainless?** Stainless closed its SDK generator to new customers in May 2026.
> `npx perseid init --from stainless.yml` reads your config, and the SDKs keep a similar call style.
> See [migrating from Stainless](docs/migrating-from-stainless.md).

## One spec in, everything your API needs out

| Output | What it is |
|---|---|
| [**SDKs**](docs/languages.md) | Rust, TypeScript, Python (sync and async), Go, Java, C# and F# (preview). Resource namespaces, typed models and errors, pagination, retries, streaming, webhooks |
| [**CLI**](packs/cli) | A command per operation, `acme customers list --limit 10`, with OAuth login, profiles, table, JSON or YAML output and `--dry-run`. Shipped with installers for the shell, PowerShell, Homebrew and npm |
| [**MCP server, code mode**](packs/mcp) | A hosted MCP server over the TypeScript SDK, for claude.ai, ChatGPT and other web clients: a model searches the SDK and runs scripts against it in a sandbox. As an npm package, a Docker image, a Cloudflare Worker or a Claude Desktop bundle |
| [**MCP server, local**](packs/cli#mcp-server) | `acme mcp`, a tool per operation, for Claude Code, Cursor and other clients with a shell |
| [**Docs site**](packages/perseid-docs) | An Astro API reference that shows each operation in the reader's SDK language, with `llms.txt` for agents. Imports Mintlify sites and keeps their URLs |
| [**Tests**](docs/workflows.md) | A test per operation in every SDK, and Arazzo workflows run against a live server |

Each output lives in a repository of its own, or next to your API, and follows the spec like the
SDKs do.

## Quick start

perseid runs from the repository that holds your OpenAPI spec, so every change to the spec
regenerates the SDKs. The SDKs can live there or in their own repositories.

```sh
npx perseid init   # pick the languages and where the SDKs live (this repo or others)
npx perseid sync   # install the perseid App on this repository and the SDK repositories
```

Commit and push what perseid wrote: the `SDKs` workflow then opens a pull request with every SDK.

To see the SDKs before pushing anything:

```sh
npx perseid generate --out /tmp/sdks   # every SDK in /tmp/sdks/<language>
```

perseid also installs with `curl -fsSL https://sh.meteroid.com/perseid | sh`
or runs as the `ghcr.io/meteroid-oss/perseid` image. Linux and macOS, x64 and arm64.

Rather keep perseid out of your API repository? Run it from a
[separate SDKs repository](docs/ci.md#a-separate-sdks-repository) that your API repo pushes the
spec to.

## What your users get

**An SDK in their language.** Lists page on their own, failed requests are retried, and each
error status has its own type:

```ts
import { Petstore, NotFoundError } from "petstore";

const petstore = new Petstore(); // reads PETSTORE_API_KEY

for await (const pet of petstore.pets.list({ status: "available" })) {
  console.log(pet.name); // every page, fetched as the loop goes
}

try {
  await petstore.pets.retrieve("pet_123");
} catch (error) {
  if (error instanceof NotFoundError) console.log(error.status, error.requestId);
}
```

<details>
<summary>The same list in Python, Go, Rust, Java, C# and F#</summary>

```python
petstore = Petstore()  # reads PETSTORE_API_KEY
for pet in petstore.pets.list(status="available"):
    print(pet.name)
```

```go
client := petstore.New("", nil) // reads PETSTORE_API_KEY
for pet, err := range client.Pets().ListAutoPaging(ctx, nil).All() { ... }
```

```rust
let client = Petstore::from_env()?;
let mut pets = client.pets().list(None).items();
while let Some(pet) = pets.next().await { println!("{}", pet?.name); }
```

```java
try (Petstore client = Petstore.fromEnv()) {
    for (Pet pet : client.pets().list()) System.out.println(pet.name());
}
```

```csharp
using var client = new PetstoreClient(); // reads PETSTORE_API_KEY
await foreach (var pet in client.Pets.ListAsync()) Console.WriteLine(pet.Name);
```

```fsharp
use client = new PetstoreClient() // reads PETSTORE_API_KEY
match! client.Pets.List(status = PetStatus.Available) with
| Ok page -> for pet in page.Data do printfn "%s" pet.Name
| Error error -> eprintfn "%s" error.Message
```

</details>

**A command line**, installed with Homebrew, npm or a shell script:

```sh
petstore auth login                     # once: the key goes to the OS keyring
petstore pets list --status available   # a table on a terminal, JSON in a pipe
petstore pets list --all --jq '.name'   # every page, through jq
```

**An MCP server**, so Claude, ChatGPT or Cursor can use your API. Locally, in one line:

```sh
claude mcp add petstore -e PETSTORE_API_KEY=sk_live_... -- npx -y petstore-mcp
```

or hosted, with an OAuth sign-in, for claude.ai and ChatGPT connectors.

**API docs that speak their SDK.** Signatures, parameter names and samples follow the language
the reader picks. Here, Meteroid's own API:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/docs-dark.gif">
  <img src=".github/docs-light.gif" alt="perseid-docs: Meteroid's ingest endpoint shown in TypeScript, Python, Go, Rust, Java and C#" width="100%">
</picture>

## Why perseid

- **Code you would write by hand.** Resource namespaces, typed models and errors, iterators over
  paginated lists. No `DefaultApi`, no `getPetsWithHttpInfo`.
- **Your CI, your repositories.** Generation runs in a GitHub Actions job you can read. No vendor
  holds your spec or your release keys.
- **Releases included.** Each pull request is sized from the spec diff, so a breaking change asks
  for a major bump. release-please tags each SDK and publishes it with trusted publishing.
- **Your edits survive.** perseid only rewrites or deletes files it marked `@generated`.
- **Your license on the output.** Each SDK gets the license you set, never AGPL.
- **No stored secret.** The perseid GitHub App lends each workflow run a token for an hour, in
  exchange for its OIDC token.

## perseid next to the others

| | perseid | Stainless | Speakeasy | Fern | openapi-generator |
|---|---|---|---|---|---|
| License | Apache-2.0 | Proprietary | AGPL-3.0 or commercial | Apache-2.0 generators, proprietary platform | Apache-2.0 |
| Runs in | Your GitHub Actions | Closed to new customers | Your CI, or their platform | Fern's cloud, or yours on Enterprise | Anywhere |
| Price | Free | Closed | Free if your SDKs are AGPL, else on quote | Free tier, then per SDK | Free |
| Idiomatic resources and pagination | Yes | Yes | Yes | Yes | No: a class per tag, no pagination |
| CLI, MCP server, docs site | All three | All three, before closing | CLI, MCP server | CLI, docs | Docs |
| Major bumps from the spec diff | Yes, with oasdiff | On Enterprise | No: from `info.version` | Autorelease, in early access | No |

Details, sources, and where others are ahead: [comparison](docs/comparison.md).

## Features

| Area | Support |
|---|---|
| Languages | Rust, TypeScript, Python (sync and async), Go, Java, C#, F# (preview) |
| Requests | Typed errors by status, retries with backoff and `Retry-After`, idempotency keys, per-call timeouts and headers |
| Auth | Bearer, basic, API keys, OAuth2 client credentials, token providers |
| Data | Cursor, page and offset pagination, server-sent events, file uploads |
| Models | Enums and unions that keep values the SDK does not know, unknown properties sent back |
| Webhooks | An opt-in [Standard Webhooks](https://www.standardwebhooks.com) verifier in every language |
| Tests | A test per operation in every SDK, run in process against the response the spec declares, and [Arazzo workflows](docs/workflows.md) run against a live server |
| Docs | An `api.md` per SDK, a README calling your API's own operations, and a [docs site](packages/perseid-docs) in every SDK language |
| Specs | Swagger 2.0, OpenAPI 3.0, 3.1 and 3.2, external `$ref`s, parameter styles, nullable and recursive schemas, webhook-only specs |
| Customizing | Middleware, resource snippets, ejectable templates, [packs](docs/customizing.md#packs) of your own |
| CI | `perseid generate --check` fails when the SDKs drift from the spec |

## How it works

```
 openapi.json changes on main
          │
          ▼
 sdks.yml ─ perseid generate --pr ─ oasdiff sizes the change
          │
          ▼
 pull request "feat(api)!: update SDKs to Acme 2.0"   ← you review and merge
          │
          ▼
 sdk-release.yml ─ release-please PR ← you merge ─ tag ─ publish to npm, PyPI, crates.io…
          │
          ▼
 targets ─ the CLI, the MCP server and the docs follow the released SDKs
```

`perseid init` and `perseid sync` write three workflows, with your own credentials:

- `sdks.yml` runs the `meteroid-oss/perseid` Action when the spec changes, and opens or updates
  one pull request per repository holding SDKs.
- `sdk-ci.yml` builds and tests each SDK a pull request or push changes.
- `sdk-release.yml` runs release-please on merge and publishes each released SDK.

The [perseid App](https://github.com/apps/perseid-sdks) has Contents and Pull requests access to
the repositories you select. Rather keep the key yourself? `npx perseid app` creates a GitHub App
of your own, or set a [fine-grained token](docs/ci.md#tokens) as the `SDK_GITHUB_TOKEN` secret.
See [CI and releases](docs/ci.md).

## Where the SDKs live

`perseid init` asks. The answer goes in `perseid.toml`:

| Layout | `perseid.toml` | Pull requests open in |
|---|---|---|
| Next to the API | `sdks = ["typescript", "python"]` | `acme/api`, in `typescript/` and `python/` |
| One repository per language | `repo = "acme/api-{lang}"` | `acme/api-typescript`, `acme/api-python` |
| One SDKs repository | `repo = "acme/api-sdks"` | `acme/api-sdks`, a folder per language |

A spec in another repository is pushed with `npx perseid connect acme/api-sdks`, and a spec
served at a URL is fetched daily. See [repository layouts](docs/ci.md#repository-layouts).

## Commands

| Command | Description |
|---|---|
| `init` | Write `perseid.toml` and the workflows. Local only: nothing is sent to GitHub. |
| `generate` | Write the SDKs. `--out <dir>` previews, `--check` fails on drift, `--pr` opens pull requests. |
| `sync` | Install the perseid App on the repositories `perseid.toml` names, and commit their release workflow. |
| `connect <owner/repo>` | In the API repository: push the spec to the SDKs repository. |
| `app` | Set up a GitHub App of your own instead of the perseid App. |
| `status` | Check the setup: secrets, workflows, last spec pushed, open pull requests, last runs. |
| `targets` | Write the [targets](docs/ci.md#targets) of `perseid.toml`: the CLI, the MCP server, a docs repository. `--out <dir>` previews, `--pr` opens pull requests. |
| `docs-data` | Print how each SDK names and calls every operation, as JSON for a docs site. See [docs data](docs/customizing.md#docs-data). |
| `inspect` | Print the model the templates receive, as JSON, with its `model_version`. |
| `eject <lang> [files]` | Copy the built-in templates and runtime of a language to `.perseid/` to edit them. `--list` lists them. |
| `tools list`, `tools install` | List or download the pinned formatters and oasdiff. |

Every command reads `perseid.toml` from the current folder or its parents, or the file `-c <path>` names.

## Docs

- [CI and releases](docs/ci.md): the Actions, tokens, spec pushes, release-please, publishing
- [Configuration](docs/configuration.md): every key of `perseid.toml`
- [Languages](docs/languages.md): what each SDK looks like
- [Auth, pagination, streaming, raw responses and encoding](docs/features.md)
- [Workflows](docs/workflows.md): Arazzo workflows as tests of every SDK, against a live server
- [Customizing](docs/customizing.md): handwritten code, middleware, snippets, templates, webhooks, packs
- [CLI pack](packs/cli): a command line and a local MCP server over the Rust SDK
- [MCP pack](packs/mcp) and [`perseid-mcp`](packages/perseid-mcp): an MCP server in code mode over the TypeScript SDK
- [`perseid-docs`](packages/perseid-docs): the docs site
- [Migrating from Stainless](docs/migrating-from-stainless.md): `perseid init --from stainless.yml`, and what changes for your users
- [Comparison](docs/comparison.md): perseid next to Stainless, Fern, Speakeasy, Scalar, openapi-generator and Kiota
- [Testing](docs/testing.md): how perseid itself is tested, for contributors

## Status

perseid generates the [Meteroid SDKs](https://github.com/search?q=org%3Ameteroid-oss+sdk&type=repositories). SDKs from the
Stripe, GitHub, OpenAI, Twilio, DigitalOcean and Linode specs compile in every language, with one
operation excluded on Stripe and on OpenAI. It is before 1.0: its configuration and output can
still change between minor versions, with the changes listed in the [changelog](CHANGELOG.md).

A construct no SDK can express is skipped or typed as untyped JSON, with a warning naming the
operation or schema. Names that clash fail generation, listed together. Leave an operation out
with `exclude = ["<operation id>"]`, and open an issue with the spec attached.

perseid started as a fork of [Svix's openapi-codegen](https://github.com/svix/openapi-codegen).

## Contributing

Bug reports with a spec attached, fixes and features are welcome. See
[CONTRIBUTING.md](CONTRIBUTING.md) for the setup, the tests, and how a change reaches all six
languages. If perseid saves you a vendor bill, a star helps others find it.

## License

Apache-2.0, see [LICENSE](LICENSE). Third-party attributions are in [NOTICE](NOTICE).
