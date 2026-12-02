# Workflows

perseid compiles [Arazzo 1.0](https://spec.openapis.org/arazzo/v1.0.1.html) workflows into a test
of every SDK. Each test runs its steps against a live server, through the SDK: it creates a
customer, reads it back, polls an export until it is done. A workflow you write once checks six
SDKs against the real API.

```toml
workflows = ["scenarios/*.arazzo.yaml"]   # relative to perseid.toml; `*` matches in file names
```

```sh
ACME_TEST_BASE_URL=https://sandbox.acme.com ACME_TEST_API_KEY=sk_test_... npm test
```

- The tests read the server's URL from `<ENV_PREFIX>_TEST_BASE_URL` and the API key from
  `<ENV_PREFIX>_TEST_API_KEY`. They are skipped unless both are set, so `npm test`, `cargo test`
  and the others pass offline. `ENV_PREFIX` is the `name` in SCREAMING_SNAKE_CASE, or
  `env_prefix` under `[context]`.
- They are separate from the SDK's own `<ENV_PREFIX>_API_KEY`, so that running the tests never
  sends a workflow to a server by accident.
- An input without a `default` or example is read from `<ENV_PREFIX>_TEST_INPUT_<NAME>`, such as
  a date a script computes: `ACME_TEST_INPUT_MONTHS_AGO_2=2026-10-01`. Its text when the input is
  a string, else the JSON it holds. A plain string input is made unique instead.
- They come with the [generated tests](languages.md#tests): `tests = false` leaves them out.
- Generation fails on anything outside the subset below, naming the file, workflow and step, for
  every workflow at once.

## An example

```yaml
arazzo: 1.0.1
info: { title: Customers, version: 1.0.0 }
sourceDescriptions:
  - name: acme
    url: ../openapi.json            # the spec perseid.toml names
  - name: testing
    url: ./testing.openapi.yaml     # endpoints only test servers have
workflows:
  - workflowId: exportCustomer
    inputs:
      type: object
      properties:
        alias: { type: string }     # no default: unique on each run
    steps:
      - stepId: create
        operationId: createCustomer
        requestBody:
          payload: { name: Ada, alias: $inputs.alias, tags: ["ref-{$inputs.alias}"] }
        successCriteria:
          - condition: $statusCode == 201
        outputs:
          id: $response.body#/id
      - stepId: export
        operationId: createExport
        parameters:
          - { name: customer_id, in: path, value: $steps.create.outputs.id }
          - { name: format, in: query, value: csv }
        outputs:
          id: $response.body#/id
      - stepId: poll
        operationId: getExport
        parameters:
          - { name: export_id, in: path, value: $steps.export.outputs.id }
        successCriteria:
          - condition: $response.body#/status == 'done'
        onFailure:
          - { name: wait, type: retry, retryAfter: 1, retryLimit: 30 }
```

## What is supported

| Arazzo | Supported |
|---|---|
| `sourceDescriptions` | OpenAPI documents. The one whose `url` is the spec of `perseid.toml` is the SDK's; with a single one, it is |
| Steps | `operationId`, plain or `$sourceDescriptions.<name>.<operationId>` |
| `parameters` | `in: path`, `query` and `header`, of scalar, enum or list-of-scalar types |
| `requestBody` | A JSON `payload`. A named object schema for operations of the spec |
| Values | Literal JSON. `$inputs.<name>` and `$steps.<id>.outputs.<name>` replace any scalar, whole or inside text: `"ref-{$inputs.alias}"` |
| `inputs` | A schema of `properties`, inline or a `$ref` to `#/components/inputs/<name>`. Each takes its `default` or first example. Without one, a plain string (no `format` nor `enum`) is made unique on each run, and any other is read from the environment |
| `outputs` | `$statusCode`, `$response.body`, `$response.body#/<json-pointer>`, `$response.header.<name>` |
| `successCriteria` | `simple` conditions: `<subject> <op> <value>`, joined by `&&`, then `\|\|` (no parentheses). The subject is `$statusCode`, `$response.body#/<json-pointer>` or `$response.header.<name>`; the operator `==`, `!=`, or `<`, `<=`, `>`, `>=` for numbers; the value a literal (JSON, or text in single quotes) or an expression. A header equals the scalar it spells: `$response.header.Idempotent-Replayed == true` |
| JSON pointers | RFC 6901, and `/length` after a list, its number of items, as Redocly Respect reads it. A pointer must fit the schema of a response the operation declares, success or error |
| `onFailure` | One `retry` action: `retryAfter` seconds (0 by default), `retryLimit` retries (1 by default) |
| Workflow `outputs` | Checked, not used by the tests |

Anything else fails generation: `operationPath`, `workflowId` and `dependsOn`, `onSuccess`, `goto`
and `end` actions, criteria on actions, `jsonpath`, `regex` and `context` criteria, parentheses in
conditions, `$request.*`, `$url` and other expressions, workflow `parameters`, `components` other
than `inputs`, cookie parameters, non-JSON bodies, and operations the SDK leaves out with
`exclude`, `only` or `x-internal`.

## How a step runs

- A step of the spec calls the SDK's method, with the arguments typed as the SDK takes them: path
  parameters, query and header parameters, the body decoded into its model.
- A step of another source description is a plain HTTP call, to the same base URL, with the API
  key sent the way the scheme the spec requires first sends it (a bearer token without any). It is
  meant for endpoints only test servers have: resetting state, advancing a clock.
- The response body a criterion or output reads is the model the SDK decoded, encoded again by
  the SDK's serializer. A field the model drops does not reach the test. A failed call answers
  with its error's status, body and headers.
- Rust's paginated calls do not expose their response: their status reads 200, without headers.
- Without `successCriteria`, a step needs a 2xx status.
- A step failing its criteria is retried when `onFailure` says so, else the test fails with the
  step, the criterion and the response.

## Where the tests are

| Language | Test |
|---|---|
| Rust | `tests/arazzo_workflows.rs` |
| TypeScript | `tests/api/workflows.arazzo.test.ts` |
| Python | `tests/test_arazzo_workflows.py` |
| Go | `arazzo_workflows_test.go`, `TestArazzo_<Id>` |
| Java | `src/test/java/.../api/ArazzoWorkflowsTest.java` |
| C# | `Acme.Tests/ArazzoWorkflowsTests.cs` |
