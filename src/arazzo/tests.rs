use super::*;
use crate::spec::Filters;

const SPEC: &str = "tests/fixtures/workflows.yaml";

fn compiled_with(documents: &[Document], excluded: &[&str]) -> Result<Value> {
    let root = Path::new(".");
    let text = spec::read(SPEC, root).unwrap();
    let filters = Filters {
        include_mode: Default::default(),
        excluded: excluded.iter().map(|s| s.to_string()).collect(),
        specified: Default::default(),
        pagination: vec![],
        detect_pagination: true,
        reserved: Default::default(),
        names: Default::default(),
        resources: Default::default(),
        models: Default::default(),
        uuid_strings: false,
    };
    let api = spec::api(&text, &filters).unwrap();
    let value = serde_json::from_str(&text).unwrap();
    let spec = Spec {
        location: SPEC,
        root,
        value: &value,
        api: &api,
    };
    compile(documents, &spec)
}

/// A document holding one workflow of `steps`, its `inputs` declaring `name` and `count`.
fn document(steps: &str) -> Document {
    let text = format!(
        r#"
arazzo: 1.0.1
info: {{ title: t, version: "1" }}
sourceDescriptions:
  - {{ name: shop, url: ../workflows.yaml }}
  - {{ name: testing, url: ./testing.yaml }}
workflows:
  - workflowId: flow
    inputs:
      type: object
      properties:
        name: {{ type: string }}
        count: {{ type: integer }}
    steps:
{steps}
"#
    );
    Document::parse(
        "t.arazzo.yaml",
        Path::new("tests/fixtures/workflows"),
        &text,
    )
    .unwrap()
}

fn error(steps: &str) -> String {
    format!("{:#}", compiled_with(&[document(steps)], &[]).unwrap_err())
}

const CREATE: &str = r#"
      - stepId: create
        operationId: createCustomer
        requestBody:
          payload: { name: $inputs.name, alias: a, currency: EUR }
        outputs:
          id: $response.body#/id"#;

#[test]
fn the_fixture_compiles() {
    let documents = load(
        &["tests/fixtures/workflows/*.arazzo.yaml".into()],
        Path::new("."),
    )
    .unwrap();
    let out = compiled_with(&documents, &[]).unwrap();
    let workflows = out["workflows"].as_array().unwrap();
    let ids: Vec<_> = workflows
        .iter()
        .map(|w| w["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "credentials",
            "customerLifecycle",
            "exportPolling",
            "testEndpoint",
            "billing"
        ]
    );

    let lifecycle = &workflows[1];
    assert_eq!(
        lifecycle["inputs"],
        json!([{ "name": "alias", "unique": true }, { "name": "name", "value": "Ada Lovelace" }])
    );
    let create = &lifecycle["steps"][0];
    assert_eq!(create["sdk"]["resource"], "customers");
    assert_eq!(create["sdk"]["body"]["schema"], "CustomerCreate");
    assert_eq!(
        create["sdk"]["body"]["value"],
        json!({
            "name": { "$expr": "inputs.name" },
            "alias": { "$expr": "inputs.alias" },
            "currency": "EUR",
            "tags": ["vip", { "$concat": ["ref-", { "$expr": "inputs.alias" }] }],
        })
    );
    assert_eq!(
        create["success"],
        json!([
            { "text": "$statusCode == 201",
              "any": [[{ "subject": "status", "op": "==", "value": 201 }]] },
            { "text": "$response.body#/currency == 'EUR'",
              "any": [[{ "subject": "body", "pointer": "/currency", "op": "==", "value": "EUR" }]] },
            { "text": "$response.body#/balance >= 0",
              "any": [[{ "subject": "body", "pointer": "/balance", "op": ">=", "value": 0 }]] },
        ])
    );
    assert_eq!(
        create["outputs"][1],
        json!({ "name": "alias", "subject": "body", "pointer": "/alias" })
    );
    let find = &lifecycle["steps"][2]["sdk"];
    assert_eq!(
        find["query_args"][1],
        json!({ "name": "currency", "ident": "currency", "required": false, "kind": "enum",
            "schema": "Currency", "values": ["EUR", "USD"], "open": false, "value": "EUR" })
    );
    assert_eq!(
        find["response"],
        json!({ "kind": "model", "schema": "CustomerList", "paginated": true })
    );
    assert_eq!(lifecycle["steps"][3]["sdk"]["response"]["kind"], "none");
    assert_eq!(
        lifecycle["outputs"],
        json!([{ "name": "customer", "value": { "$expr": "steps.create.outputs.id" } }])
    );

    let poll = &workflows[2]["steps"][3];
    assert_eq!(poll["retry"], json!({ "after_ms": 100, "limit": 10 }));
    assert_eq!(
        workflows[2]["steps"][1]["sdk"]["header_args"][0]["name"],
        "Idempotency-Key"
    );

    assert!(
        workflows[3]["inputs"]
            .as_array()
            .unwrap()
            .contains(&json!({ "name": "rows", "env": "ROWS", "text": false }))
    );
    let complete = &workflows[3]["steps"][2]["http"];
    assert_eq!(complete["method"], "POST");
    assert_eq!(complete["path"], "/testing/exports/{export_id}/complete");
    assert_eq!(
        complete["body"],
        json!({ "rows": { "$expr": "inputs.rows" } })
    );
    assert_eq!(
        out["http_auth"],
        json!({ "in": "header", "name": "X-Api-Key", "prefix": "" })
    );

    let billing = &workflows[4];
    assert_eq!(
        billing["summary"],
        "Credit a customer through an operation the SDK leaves out, give it a decimal credit limit, then charge it."
    );
    let credit = &billing["steps"][1]["http"];
    assert_eq!(credit["path"], "/customers/{customer_id}/credits");
}

#[test]
fn steps_without_criteria_need_a_success_status() {
    let out = compiled_with(&[document(CREATE)], &[]).unwrap();
    assert_eq!(out["workflows"][0]["steps"][0]["success"], json!([]));
    assert_eq!(
        out["http_auth"],
        Value::Null,
        "no step calls another source"
    );
}

#[test]
fn unused_inputs_need_no_value() {
    let out = compiled_with(&[document(CREATE)], &[]).unwrap();
    assert_eq!(
        out["workflows"][0]["inputs"],
        json!([{ "name": "name", "unique": true }])
    );
    let steps = r#"
      - stepId: list
        operationId: listCustomers
        parameters: [{ name: limit, in: query, value: $inputs.count }]"#;
    let out = compiled_with(&[document(steps)], &[]).unwrap();
    assert_eq!(
        out["workflows"][0]["inputs"],
        json!([{ "name": "count", "env": "COUNT", "text": false }]),
        "read from the environment"
    );
}

#[test]
fn criteria_combine_clauses_compare_expressions_and_read_headers() {
    let steps = format!(
        "{CREATE}\n        successCriteria:\n          - condition: \"$statusCode == 201 || $statusCode == 409 && $response.header.X-Replayed == 'true'\"\n      - stepId: get\n        operationId: getCustomer\n        parameters: [{{ name: customer_id, in: path, value: $steps.create.outputs.id }}]\n        successCriteria:\n          - condition: $response.body#/id == $steps.create.outputs.id\n          - condition: $response.body#/tags/length > 0\n        outputs:\n          request: $response.header.Request-Id"
    );
    let out = compiled_with(&[document(&steps)], &[]).unwrap();
    let steps = &out["workflows"][0]["steps"];
    assert_eq!(
        steps[0]["success"][0]["any"],
        json!([
            [{ "subject": "status", "op": "==", "value": 201 }],
            [
                { "subject": "status", "op": "==", "value": 409 },
                { "subject": "header", "name": "x-replayed", "op": "==", "value": "true" },
            ],
        ])
    );
    assert_eq!(
        steps[1]["success"][0]["any"][0][0]["value"],
        json!({ "$expr": "steps.create.outputs.id" })
    );
    assert_eq!(
        steps[1]["success"][1]["any"][0][0]["pointer"],
        "/tags/length"
    );
    assert_eq!(
        steps[1]["outputs"][0],
        json!({ "name": "request", "subject": "header", "header": "request-id" })
    );
    assert_eq!(
        split_outside_quotes("$response.body#/a == '||' || $statusCode == 1", "||").unwrap(),
        ["$response.body#/a == '||' ", " $statusCode == 1"]
    );
}

#[test]
fn parentheses_group_clauses() {
    let groups =
        |c: &str| disjunction(c).map(|g| g.iter().map(|a| a.join(" & ")).collect::<Vec<_>>());
    assert_eq!(groups("(a || b) && c").unwrap(), ["a & c", "b & c"]);
    assert_eq!(
        groups("a || (b && (c || d))").unwrap(),
        ["a", "b & c", "b & d"]
    );
    assert_eq!(groups("x == ')' && (y)").unwrap(), ["x == ')' & y"]);
    assert_eq!(groups("(a || b"), None);
    let steps = "      - stepId: s\n        operationId: listCustomers\n        successCriteria: [{ condition: \"($statusCode == 200 || $statusCode == 204\" }]";
    assert_eq!(
        error(steps),
        "t.arazzo.yaml: workflow `flow`, step `s`: success criterion `($statusCode == 200 || $statusCode == 204` has unbalanced parentheses"
    );
}

#[test]
fn what_is_not_supported_is_named_with_its_workflow_and_step() {
    let at = "t.arazzo.yaml: workflow `flow`, step `s`: ";
    let cases = [
        (
            "operationPath: '{$sourceDescriptions.shop.url}#/paths/~1customers/get'",
            "steps call an operation by `operationId`, not `operationPath` or `workflowId`",
        ),
        (
            "operationId: listCustomers\n        onSuccess: [{ name: e, type: end }]",
            "`onSuccess` actions are not supported in workflows, steps run in order",
        ),
        (
            "operationId: listCustomers\n        onFailure: [{ name: g, type: goto, stepId: s }]",
            "`onFailure` takes one `retry` action, the only one workflows support",
        ),
        (
            "operationId: listCustomers\n        successCriteria: [{ condition: $.data, context: $response.body, type: jsonpath }]",
            "`context` of a success criterion is not supported in workflows",
        ),
        (
            "operationId: listCustomers\n        successCriteria: [{ condition: $request.header.X-Id == 'a' }]",
            "success criterion `$request.header.X-Id == 'a'` is not `<subject> <op> <value>`, the subject `$statusCode`, `$response.body#/<json-pointer>` or `$response.header.<name>`, the value a literal or an expression",
        ),
        (
            "operationId: listCustomers\n        successCriteria: [{ condition: $statusCode == $url }]",
            "`$url` is not supported in workflows, which read `$inputs.<name>` and `$steps.<id>.outputs.<name>`",
        ),
        (
            "operationId: listCustomers\n        successCriteria: [{ condition: $response.body#/data < 'b' }]",
            "success criterion `$response.body#/data < 'b'` orders a value other than a number",
        ),
        (
            "operationId: listCustomers\n        outputs: { h: $request.header.X-Id }",
            "output `h` is \"$request.header.X-Id\": outputs are `$statusCode`, `$response.body#/<json-pointer>` or `$response.header.<name>`",
        ),
        (
            "operationId: listCustomers\n        parameters: [{ name: limit, in: query, value: $url }]",
            "`$url` is not supported in workflows, which read `$inputs.<name>` and `$steps.<id>.outputs.<name>`",
        ),
        (
            "operationId: listCustomers\n        parameters: [{ name: limit, in: query, value: ten }]",
            "parameter `limit` is \"ten\", not a value of type integer",
        ),
        (
            "operationId: listCustomers\n        parameters: [{ name: currency, in: query, value: GBP }]",
            "parameter `currency` is \"GBP\", not a value of type Currency",
        ),
        (
            "operationId: listCustomers\n        parameters: [{ name: page, in: query, value: 1 }]",
            "`listCustomers` has no query parameter `page`",
        ),
        (
            "operationId: listCustomers\n        parameters: [{ name: s, in: cookie, value: 1 }]",
            "parameter `s` is `in: \"cookie\"`, workflows send `path`, `query` and `header` parameters",
        ),
        (
            "operationId: getCustomer",
            "`getCustomer` needs the path parameter `customer_id`",
        ),
        (
            "operationId: createCustomer",
            "`createCustomer` needs a `requestBody`",
        ),
        (
            "operationId: listCustomers\n        requestBody: { payload: {} }",
            "`listCustomers` takes no request body",
        ),
        (
            "operationId: createCustomer\n        requestBody: { contentType: text/plain, payload: a }",
            "the request body is `text/plain`, workflows send JSON bodies only",
        ),
        (
            "operationId: getCustomer\n        parameters: [{ name: customer_id, in: path, value: $steps.later.outputs.id }]",
            "`$steps.later.outputs.id` reads a step that has not run before",
        ),
        (
            "operationId: getCustomer\n        parameters: [{ name: customer_id, in: path, value: $inputs.missing }]",
            "`$inputs.missing` reads an input that `inputs` does not declare (only top-level inputs can be read)",
        ),
        (
            "operationId: deleteCustomer\n        parameters: [{ name: customer_id, in: path, value: c }]\n        outputs: { m: $response.body#/reason }",
            "output `m` reads `/reason`, which no response of `deleteCustomer` has: `` (Error) has no property `reason`",
        ),
        (
            "operationId: listCustomers\n        successCriteria: [{ condition: $response.body#/data/size == 0 }]",
            "a success criterion reads `/data/size`, which no response of `listCustomers` has: `/data` is a list, and `size` no index nor `length`",
        ),
        (
            "operationId: listCustomers\n        outputs: { c: $response.body#/data/0/currency/code }",
            "output `c` reads `/data/0/currency/code`, which no response of `listCustomers` has: `/data/0/currency` (Currency) has no property `code`",
        ),
        (
            "operationId: refund",
            "no operation `refund` in the spec or the other source descriptions",
        ),
        (
            "operationId: $sourceDescriptions.billing.refund",
            "`$sourceDescriptions.billing.refund`: no source description is named `billing`",
        ),
        (
            "operationId: completeExport",
            "`completeExport` needs the path parameter `export_id`",
        ),
    ];
    for (step, message) in cases {
        let steps = format!("      - stepId: s\n        {step}");
        assert_eq!(error(&steps), format!("{at}{message}"), "{step}");
    }
}

#[test]
fn outputs_of_earlier_steps_are_checked() {
    let steps = format!(
        "{CREATE}\n      - stepId: get\n        operationId: getCustomer\n        parameters: [{{ name: customer_id, in: path, value: $steps.create.outputs.uid }}]"
    );
    assert_eq!(
        error(&steps),
        "t.arazzo.yaml: workflow `flow`, step `get`: `$steps.create.outputs.uid`: step `create` has no output `uid`"
    );
}

#[test]
fn operations_left_out_of_the_sdk_are_plain_http_calls() {
    let steps = "      - stepId: s\n        operationId: listCustomers\n        parameters: [{ name: limit, in: query, value: 1 }]";
    let out = compiled_with(&[document(steps)], &["listCustomers"]).unwrap();
    let step = &out["workflows"][0]["steps"][0];
    assert_eq!(step.get("sdk"), None);
    assert_eq!(
        step["http"],
        json!({ "operation_id": "listCustomers", "method": "GET", "path": "/customers",
            "path_args": [], "query": [{ "name": "limit", "value": 1 }], "headers": [], "body": null })
    );
}

#[test]
fn workflow_ids_are_unique_across_files() {
    let steps = "      - stepId: s\n        operationId: listCustomers";
    let error = compiled_with(&[document(steps), document(steps)], &[]).unwrap_err();
    assert_eq!(
        format!("{error:#}"),
        "t.arazzo.yaml: workflow `flow`: `flow` is also the id of a workflow of t.arazzo.yaml"
    );
}

#[test]
fn the_spec_source_is_the_one_pointing_at_it() {
    let text = r#"
arazzo: 1.0.0
info: { title: t, version: "1" }
sourceDescriptions:
  - { name: a, url: ./testing.yaml }
  - { name: b, url: ./other.yaml }
workflows: []
"#;
    let doc = Document::parse("t.yaml", Path::new("tests/fixtures/workflows"), text).unwrap();
    assert_eq!(
        format!("{:#}", compiled_with(&[doc], &[]).unwrap_err()),
        "t.yaml: no single source description is the spec (tests/fixtures/workflows.yaml): point the `url` of one at it"
    );
    let text = "arazzo: 2.0.0\nsourceDescriptions: []\nworkflows: []";
    let doc = Document::parse("t.yaml", Path::new("."), text).unwrap();
    assert_eq!(
        format!("{:#}", compiled_with(&[doc], &[]).unwrap_err()),
        "t.yaml: `arazzo` is String(\"2.0.0\"), perseid reads Arazzo 1.0"
    );
}

#[test]
fn criteria_literals() {
    assert_eq!(literal("'it''s'"), Some(json!("it's")));
    assert_eq!(literal("\"done\""), Some(json!("done")));
    assert_eq!(literal("-1.5"), Some(json!(-1.5)));
    assert_eq!(literal("null"), Some(Value::Null));
    assert_eq!(literal("[1]"), None);
    assert_eq!(literal("done"), None);
}

#[test]
fn file_patterns() {
    assert!(wildcard("*.arazzo.yaml", "shop.arazzo.yaml"));
    assert!(!wildcard("*.arazzo.yaml", "shop.yaml"));
    assert!(wildcard("a*b*c", "abxbc"));
    let error = load(&["tests/fixtures/none/*.yaml".into()], Path::new(".")).unwrap_err();
    assert_eq!(
        error.to_string(),
        "`workflows`: no file matches `tests/fixtures/none/*.yaml`"
    );
}
