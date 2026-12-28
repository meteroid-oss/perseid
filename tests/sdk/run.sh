#!/usr/bin/env bash
# Generates the petstore SDK with webhooks enabled and runs the language's extension tests.
# usage: tests/sdk/run.sh <rust|typescript|python|go|java|csharp|fsharp>
set -euo pipefail
lang=${1:?usage: run.sh <language>}
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cp "$here/../fixtures/petstore.yaml" "$work/openapi.yaml"
cd "$work"
perseid init --sdks "$lang"
sed -i '/^name = /a webhooks = true' perseid.toml
if [ "$lang" = rust ]; then sed -i 's/^base_url = .*/base_url = ""/' perseid.toml; fi
if [ "$lang" = go ]; then sed -i '/^\[go\]$/a module = "github.com/petstore/petstore-go"' perseid.toml; fi
if [ "$lang" = csharp ]; then printf '\n[csharp.context]\ndependency_injection = true\n' >> perseid.toml; fi
perseid generate "$lang"
cp -r "$here/$lang/." "$lang/"
cd "$lang"

case "$lang" in
  rust)
    export CARGO_TARGET_DIR="$work/target"
    cargo test --features webhooks,tracing
    # The tests of tests/sdk/rust/torture run on the SDK of tests/fixtures/torture.yaml.
    (mkdir "$work/torture" && cd "$work/torture" \
      && perseid init --sdks rust --spec "$here/../fixtures/torture.yaml" > /dev/null \
      && sed -i '/^name = /a idempotency_keys = true\nheaders = { Torture-Version = "{info.version}" }' perseid.toml \
      && perseid generate rust > /dev/null \
      && mkdir -p rust/tests && cp "$here/rust/torture/"*.rs rust/tests/ \
      && cd rust && cargo test)
    # The OAuth2 client credentials tests run on the SDK of tests/fixtures/oauth.yaml.
    (mkdir "$work/oauth" && cd "$work/oauth" \
      && perseid init --sdks rust --spec "$here/../fixtures/oauth.yaml" > /dev/null \
      && perseid generate rust > /dev/null \
      && mkdir -p rust/tests && cp "$here/rust/oauth/"*.rs rust/tests/ \
      && cd rust && cargo test --test oauth)
    # The decoding of unions sharing a JSON type, best-match unions and open enums run on the SDK
    # of tests/fixtures/edge-unions.yaml.
    (mkdir "$work/unions" && cd "$work/unions" \
      && perseid init --sdks rust --spec "$here/../fixtures/edge-unions.yaml" > /dev/null \
      && perseid generate rust > /dev/null \
      && mkdir -p rust/tests && cp "$here/rust/unions/"*.rs rust/tests/ \
      && cd rust && cargo test --test models --test client --test approvals)
    # Union variants sharing a tag, which Rust, Python and Java send as they declare it.
    (mkdir "$work/tags" && cd "$work/tags" \
      && perseid init --sdks rust --spec "$here/rust/tags/openapi.yaml" > /dev/null \
      && perseid generate rust > /dev/null \
      && mkdir -p rust/tests && cp "$here/rust/tags/tags.rs" rust/tests/ \
      && cd rust && cargo test --test tags)
    # The multipart `_stream` twin of tests/fixtures/edge-operations.yaml.
    (mkdir "$work/operations" && cd "$work/operations" \
      && perseid init --sdks rust --spec "$here/../fixtures/edge-operations.yaml" > /dev/null \
      && perseid generate rust > /dev/null \
      && mkdir -p rust/tests && cp "$here/rust/operations/"*.rs rust/tests/ \
      && cd rust && cargo test --test twins) ;;
  typescript)
    # The tests generate more SDKs themselves (features, torture, realworld and, with
    # `int64 = "bigint"` and `"string"`, the round trips of torture and every edge fixture).
    npm install --no-audit --no-fund && npm run build
    FIXTURES="$here/../fixtures" node --test test/*.test.mjs ;;
  python)
    # The tests generate more SDKs themselves, with the `perseid` binary of the PATH: the torture
    # fixture and the features fixture (client behavior).
    uv venv -q && uv pip install -q -e .
    FIXTURES="$here/../fixtures" .venv/bin/python -m unittest discover -s tests -v ;;
  go)
    go vet ./... && go test ./...
    # The tests of tests/sdk/go/_torture run on the SDK of tests/fixtures/torture.yaml.
    (mkdir "$work/torture" && cd "$work/torture" \
      && perseid init --sdks go --spec "$here/../fixtures/torture.yaml" > /dev/null \
      && sed -i '/^name = /a idempotency_keys = true\nheaders = { Torture-Version = "{info.version}" }' perseid.toml \
      && perseid generate go > /dev/null \
      && cp "$here/go/_torture/"*_test.go go/ \
      && cd go && go vet ./... && go test ./...)
    # The OAuth2 client credentials tests run on the SDK of tests/fixtures/oauth.yaml.
    (mkdir "$work/oauth" && cd "$work/oauth" \
      && perseid init --sdks go --spec "$here/../fixtures/oauth.yaml" > /dev/null \
      && perseid generate go > /dev/null \
      && cp "$here/go/_oauth/"*_test.go go/ \
      && cd go && go vet ./... && go test ./...)
    # The decoding of unions sharing a JSON type, best-match unions, union bodies, hoisted
    # variants and open enums run on the SDK of tests/fixtures/edge-unions.yaml.
    (mkdir "$work/unions" && cd "$work/unions" \
      && perseid init --sdks go --spec "$here/../fixtures/edge-unions.yaml" > /dev/null \
      && perseid generate go > /dev/null \
      && cp "$here/go/_unions/"*_test.go go/ \
      && cd go && go vet ./... && go test ./...)
    # Union variants sharing a tag, on the spec of the Rust tests.
    (mkdir "$work/tags" && cd "$work/tags" \
      && perseid init --sdks go --spec "$here/rust/tags/openapi.yaml" > /dev/null \
      && perseid generate go > /dev/null \
      && cp "$here/go/_tags/"*_test.go go/ \
      && cd go && go vet ./... && go test ./...) ;;
  java)
    gradle_test() {
      cat >> build.gradle <<'GRADLE'
dependencies {
    testImplementation 'org.junit.jupiter:junit-jupiter:5.11.4'
    testRuntimeOnly 'org.junit.platform:junit-platform-launcher:1.11.4'
}
test { useJUnitPlatform(); testLogging { events "passed", "skipped", "failed"; exceptionFormat "full" } }
GRADLE
      gradle test --no-daemon
    }
    rm -rf _torture _oauth _unions _tags _forms && gradle_test
    mkdir "$work/torture" && cp "$here/../fixtures/torture.yaml" "$work/torture/openapi.yaml"
    # Without servers, the client has no default base URL.
    sed -i '/^servers:/,/^paths:/{/^paths:/!d}' "$work/torture/openapi.yaml"
    # The tests of tests/sdk/java/_torture.
    (cd "$work/torture" && perseid init --sdks java \
      && sed -i '/^name = /a idempotency_keys = true\nheaders = { Torture-Version = "{info.version}" }' perseid.toml && perseid generate java \
      && cp -r "$here/java/_torture/." java/ && cd java && gradle_test)
    # The OAuth2 client credentials tests run on the SDK of tests/fixtures/oauth.yaml.
    (mkdir "$work/oauth" && cd "$work/oauth" \
      && perseid init --sdks java --spec "$here/../fixtures/oauth.yaml" > /dev/null \
      && perseid generate java > /dev/null \
      && cp -r "$here/java/_oauth/." java/ && cd java && gradle_test)
    # The decoding of unions sharing a JSON type, best-match unions, union bodies and open enums
    # run on the SDK of tests/fixtures/edge-unions.yaml.
    (mkdir "$work/unions" && cd "$work/unions" \
      && perseid init --sdks java --spec "$here/../fixtures/edge-unions.yaml" > /dev/null \
      && perseid generate java > /dev/null \
      && cp -r "$here/java/_unions/." java/ && cd java && gradle_test)
    # Union variants sharing a tag, on the spec of the Rust tests.
    (mkdir "$work/tags" && cd "$work/tags" \
      && perseid init --sdks java --spec "$here/rust/tags/openapi.yaml" > /dev/null \
      && perseid generate java > /dev/null \
      && cp -r "$here/java/_tags/." java/ && cd java && gradle_test)
    # A form operation that also answers an event stream, and file uploads.
    (mkdir "$work/forms" && cd "$work/forms" \
      && perseid init --sdks java --spec "$here/java/_forms/openapi.yaml" > /dev/null \
      && perseid generate java > /dev/null \
      && cp -r "$here/java/_forms/src" java/ && cd java && gradle_test) ;;
  csharp)
    rm -rf _torture _oauth _unions _tags _twins && dotnet test Tests
    # The tests of tests/sdk/csharp/_torture run on the SDK of tests/fixtures/torture.yaml, with no
    # default base URL.
    (mkdir "$work/torture" && cd "$work/torture" \
      && perseid init --sdks csharp --spec "$here/../fixtures/torture.yaml" > /dev/null \
      && sed -i '/^name = /a idempotency_keys = true\nheaders = { Torture-Version = "{info.version}" }' perseid.toml \
      && sed -i 's/^base_url = .*/base_url = ""/' perseid.toml \
      && perseid generate csharp > /dev/null \
      && cp -r "$here/csharp/_torture/." csharp/ && cd csharp && dotnet test Tests)
    # The OAuth2 client credentials tests run on the SDK of tests/fixtures/oauth.yaml.
    (mkdir "$work/oauth" && cd "$work/oauth" \
      && perseid init --sdks csharp --spec "$here/../fixtures/oauth.yaml" > /dev/null \
      && perseid generate csharp > /dev/null \
      && cp -r "$here/csharp/_oauth/." csharp/ && cd csharp && dotnet test Tests)
    # The decoding of unions sharing a JSON type, best-match unions, union bodies and open enums
    # run on the SDK of tests/fixtures/edge-unions.yaml.
    (mkdir "$work/unions" && cd "$work/unions" \
      && perseid init --sdks csharp --spec "$here/../fixtures/edge-unions.yaml" > /dev/null \
      && perseid generate csharp > /dev/null \
      && cp -r "$here/csharp/_unions/." csharp/ && cd csharp && dotnet test Tests)
    # Union variants sharing a tag.
    (mkdir "$work/tags" && cd "$work/tags" \
      && perseid init --sdks csharp --spec "$here/rust/tags/openapi.yaml" > /dev/null \
      && perseid generate csharp > /dev/null \
      && cp -r "$here/csharp/_tags/." csharp/ && cd csharp && dotnet test Tests)
    # A multipart body with a `_stream` twin.
    (mkdir "$work/twins" && cd "$work/twins" \
      && perseid init --sdks csharp --spec "$here/csharp/_twins/openapi.yaml" > /dev/null \
      && perseid generate csharp > /dev/null \
      && cp -r "$here/csharp/_twins/Tests" csharp/ && cd csharp && dotnet test Tests) ;;
  fsharp)
    rm -rf _torture _oauth _unions _tags _twins _params && dotnet test Tests
    # The tests of tests/sdk/fsharp/_torture run on the SDK of tests/fixtures/torture.yaml, with no
    # default base URL.
    (mkdir "$work/torture" && cd "$work/torture" \
      && perseid init --sdks fsharp --spec "$here/../fixtures/torture.yaml" > /dev/null \
      && sed -i '/^name = /a idempotency_keys = true\nheaders = { Torture-Version = "{info.version}" }' perseid.toml \
      && sed -i 's/^base_url = .*/base_url = ""/' perseid.toml \
      && perseid generate fsharp > /dev/null \
      && cp -r "$here/fsharp/_torture/." fsharp/ && cd fsharp && dotnet test Tests)
    # The OAuth2 client credentials tests run on the SDK of tests/fixtures/oauth.yaml.
    (mkdir "$work/oauth" && cd "$work/oauth" \
      && perseid init --sdks fsharp --spec "$here/../fixtures/oauth.yaml" > /dev/null \
      && perseid generate fsharp > /dev/null \
      && cp -r "$here/fsharp/_oauth/." fsharp/ && cd fsharp && dotnet test Tests)
    # Unions sharing a JSON type, best-match unions, union bodies and open enums, on the SDK of
    # tests/fixtures/edge-unions.yaml.
    (mkdir "$work/unions" && cd "$work/unions" \
      && perseid init --sdks fsharp --spec "$here/../fixtures/edge-unions.yaml" > /dev/null \
      && perseid generate fsharp > /dev/null \
      && cp -r "$here/fsharp/_unions/." fsharp/ && cd fsharp && dotnet test Tests)
    # Union variants sharing a tag.
    (mkdir "$work/tags" && cd "$work/tags" \
      && perseid init --sdks fsharp --spec "$here/rust/tags/openapi.yaml" > /dev/null \
      && perseid generate fsharp > /dev/null \
      && cp -r "$here/fsharp/_tags/." fsharp/ && cd fsharp && dotnet test Tests)
    # A multipart body with a `_stream` twin, on the spec of the C# twins tests.
    (mkdir "$work/twins" && cd "$work/twins" \
      && perseid init --sdks fsharp --spec "$here/csharp/_twins/openapi.yaml" > /dev/null \
      && perseid generate fsharp > /dev/null \
      && cp -r "$here/fsharp/_twins/." fsharp/ && cd fsharp && dotnet test Tests)
    # Parameter and form styles, where paging starts, and failures outside the happy path.
    (mkdir "$work/params" && cd "$work/params" \
      && perseid init --sdks fsharp --spec "$here/fsharp/_params/openapi.yaml" > /dev/null \
      && perseid generate fsharp > /dev/null \
      && cp -r "$here/fsharp/_params/Tests" fsharp/ && cd fsharp && dotnet test Tests) ;;
esac
