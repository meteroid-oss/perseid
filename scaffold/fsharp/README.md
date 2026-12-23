{% import "docs.jinja" as docs -%}
{% set call = examples.call -%}
{% set list = examples.list -%}
{% macro call_of() %}{% if call %}{{ docs.call(call) }}{% else %}client.SomeResource.SomeMethod(){% endif %}{% endmacro -%}
# @@CLIENT_NAME@@ F# SDK

@@DESCRIPTION@@

## Install

```sh
dotnet add package @@PACKAGE_NAME@@
```

Targets .NET Standard 2.1: .NET Core 3.0 and later, .NET 5 and later, Mono and Unity. Every method of the API is listed in [api.md](api.md).

## Usage

```fsharp
open @@PACKAGE_NAME@@
open @@PACKAGE_NAME@@.Models

use client = new @@CLIENT_NAME@@Client({ @@CLIENT_NAME@@ClientOptions.Default with Token = Some "your-api-key"{% if not sdk.has_default_base_url %}; BaseUrl = Some "https://api.example.com"{% endif %} })

task {
    match! {{ call_of() }} with
    | Ok result -> printfn "%A" result
    | Error error -> eprintfn "%s" error.Message
}
```

`new @@CLIENT_NAME@@Client()` reads the key from `@@ENV_PREFIX@@_API_KEY`, and `@@ENV_PREFIX@@_BASE_URL`
overrides the base URL; what you set in `@@CLIENT_NAME@@ClientOptions` wins. Create one client and
reuse it: it is thread-safe and pools connections. To send requests through your own `HttpClient`,
set `HttpClient = Some httpClient`.

When the API uses OAuth2 client credentials, set `ClientId` and `ClientSecret` (else
`@@ENV_PREFIX@@_CLIENT_ID` and `@@ENV_PREFIX@@_CLIENT_SECRET`): the client then gets an access
token on first use, keeps it until it is about to expire and gets another when the API rejects it.
A `Token` takes precedence.

Resources hang off the client as properties. Every method returns a
`Task<Result<'T, ApiError>>` and takes optional `requestOptions` and `cancellationToken`; optional
parameters are F# optional arguments (`client.Pets.List(limit = 10)`).

Models are immutable records: optional and nullable properties are `option`s, and
`Model.Create(...)` takes the required ones, so `{ Model.Create(...) with Tag = Some "x" }` builds
the rest. Enums are unions whose `Other` case keeps the values a newer API sends. Properties this
SDK version does not know are kept in `AdditionalProperties` and sent back.

## Errors

A failed request is an `Error` of `ApiError`; only cancellation and an unusable argument, such as a
`..` path parameter, throw:

```fsharp
match! {{ call_of() }} with
| Ok value -> ()
| Error(NotFound e) -> printfn "not found: %s" e.Body
| Error(RateLimited e) -> printfn "retry after %A" (e.Header "retry-after")
| Error(Timeout | Network _) -> printfn "the API could not be reached"
| Error error -> printfn "%s" error.Message
```

Error responses carry an `HttpError` with the `Status`, `Body` and `Headers`; `TryDecode<'E>()`
reads the body as one of the error models of the API. A response the SDK cannot read is a `Decode`
error. `ApiResult.orThrow` turns a result into its value, raising an `ApiException` on error.

## Retries and timeouts

Connection errors, timeouts, 408, 429 and 5xx responses are retried twice with jittered backoff
(0.5s, then 1s), honoring `Retry-After` and `retry-after-ms` up to a minute, when the request is
idempotent, and 429 responses of every request. Each attempt times out after @@TIMEOUT@@ seconds.

```fsharp
let client = new @@CLIENT_NAME@@Client({ @@CLIENT_NAME@@ClientOptions.Default with MaxRetries = 5; Timeout = TimeSpan.FromSeconds 20.0 })
```

`RequestOptions` override them for one call, and add headers and an idempotency key:

```fsharp
let once = { RequestOptions.Default with MaxRetries = Some 0; Headers = [ "X-Trace-Id", "abc" ] }
{% set example = call_of() | string -%}
{{ (example[:-2] ~ "(requestOptions = once)") if example[-2:] == "()" else (example[:-1] ~ ", requestOptions = once)") }}
```
{% if list %}
## Pagination

A paginated operation has an `All` twin, an `IAsyncEnumerable` of every item of every page,
fetched as it is read; an error ends it:

```fsharp
open FSharp.Control

{{ docs.resource(list.resource_path) }}.{{ docs.method(list.operation) }}All()
|> TaskSeq.iter (function
    | Ok item -> printfn "%A" item
    | Error error -> eprintfn "%s" error.Message)
```
{% endif %}

## Streaming and files

An operation answering server-sent events returns an `EventStream<'T>`, an `IAsyncEnumerable` of
each event's data as it arrives; an error ends it. Dispose of it once read.

A binary body is an `Upload` (`Upload.FromBytes`, `Upload.FromStream`, `Upload.FromFile`), a
multipart body a record of its fields, and a binary response a `BinaryResponse` to read with
`ReadAsBytes()`, `OpenStream()` or `WriteToFile(path)`.
