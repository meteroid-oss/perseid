#!/bin/sh
# Runs the workflow tests of one SDK of tests/fixtures/workflows.yaml against the mock server:
# run.sh <language> <sdk-dir>. The SDK is generated with `name = "Shop"` and
# `workflows = ["workflows/*.arazzo.yaml"]` (see docs/testing.md).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
lang=$1
cd "$2"
url=$(mktemp)
python3 -u "$here/mock_server.py" > "$url" &
mock=$!
trap 'kill $mock; rm -f "$url"' EXIT
while [ ! -s "$url" ]; do sleep 0.1; done
SHOP_TEST_BASE_URL=$(cat "$url")
SHOP_TEST_API_KEY=test-key
SHOP_TEST_INPUT_ROWS=42
export SHOP_TEST_BASE_URL SHOP_TEST_API_KEY SHOP_TEST_INPUT_ROWS
case $lang in
  typescript) npx tsc -p tsconfig.test.json && cd dist-test && node --test tests/api/workflows.arazzo.test.js ;;
  python) uv run python -m unittest tests.test_arazzo_workflows -v ;;
  go) go test -run 'TestArazzo' -count=1 -v . ;;
  rust) cargo test --test arazzo_workflows ;;
  java) gradle --no-daemon -q --max-workers=1 test --tests '*ArazzoWorkflowsTest' ;;
  csharp) dotnet test --filter 'FullyQualifiedName~ArazzoWorkflowsTests' ;;
  fsharp) dotnet test --filter 'FullyQualifiedName~ArazzoWorkflowsTests' ;;
esac
