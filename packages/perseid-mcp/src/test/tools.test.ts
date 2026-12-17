// The server's own tools and their MCP Apps views, as an MCP client sees them over HTTP.
import assert from "node:assert/strict";
import { test } from "node:test";

import { Client, StreamableHTTPClientTransport } from "@modelcontextprotocol/client";

import { APP_MIME_TYPE, createHandler, defineTool, z, type Api, type HttpOptions } from "../index.js";
import { quickjsSandbox } from "../sandbox/quickjs.js";

interface Acme {
  whoami: { retrieve(): Promise<string | undefined> };
  plans: { change(id: string): Promise<unknown> };
}

const operation = (accessor: string, method: string) => ({
  accessor,
  signature: `${accessor}(): Promise<unknown>`,
  method,
  path: `/${accessor}`,
  summary: "",
  description: "",
  deprecated: false,
  paginated: false,
  types: [],
});

const api: Api<Acme> = {
  name: "Acme",
  server: "@acme/acme-mcp",
  version: "1.0.0",
  envPrefix: "ACME",
  instructions: "",
  corpus: { package: "acme", operations: [operation("whoami.retrieve", "GET"), operation("plans.change", "POST")], models: {} },
  client: ({ apiKey, fetch = globalThis.fetch }) => ({
    whoami: { retrieve: async () => apiKey },
    plans: { change: async (id) => fetch(`https://api.acme.test/plans/${id}`, { method: "POST" }) },
  }),
};

const whoami = defineTool(api, {
  name: "show_whoami",
  description: "Shows who the key belongs to",
  inputSchema: z.object({ shout: z.boolean().optional() }),
  annotations: { readOnlyHint: true },
  app: "whoami",
  async handler({ shout }, { client }) {
    const who = (await client.whoami.retrieve()) ?? "";
    return { content: [{ type: "text", text: shout ? who.toUpperCase() : who }], structuredContent: { who } };
  },
});

const apply = defineTool(api, {
  name: "apply_plan_change",
  description: "Applies the plan change the user approved",
  inputSchema: z.object({ id: z.string() }),
  visibility: ["app"],
  async handler({ id }, { client }) {
    await client.plans.change(id);
    return { content: [{ type: "text", text: "applied" }] };
  },
});

const failing = defineTool(api, {
  name: "failing",
  description: "Fails as the SDK does",
  inputSchema: z.object({}),
  async handler() {
    throw Object.assign(new Error("not found"), { status: 404, body: '{"code":"missing"}' });
  },
});

const verbose = defineTool(api, {
  name: "verbose",
  description: "Says too much",
  inputSchema: z.object({}),
  async handler() {
    return { content: [{ type: "text", text: "x".repeat(200) }] };
  },
});

const options: HttpOptions<Acme> = {
  sandbox: quickjsSandbox(),
  maxChars: 100,
  tools: [whoami, apply, failing, verbose],
  apps: [{ name: "whoami", html: "<!doctype html><title>whoami</title>", csp: { connectDomains: ["https://api.acme.test"] }, prefersBorder: true }],
  deny: { "plans.change": "use preview_plan_change, which the user approves" },
};

async function connect(extra: Partial<HttpOptions<Acme>> = {}): Promise<Client> {
  const handler = createHandler(api, { ...options, ...extra });
  const client = new Client({ name: "test", version: "1.0.0" });
  await client.connect(
    new StreamableHTTPClientTransport(new URL("https://mcp.acme.test/mcp"), {
      fetch: ((input: string | URL | Request, init?: RequestInit) => handler(new Request(input, init))) as typeof fetch,
      requestInit: { headers: { authorization: "Bearer sk_test" } },
    }),
  );
  return client;
}

const text = (result: unknown) => ((result as { content: { text: string }[] }).content[0]!.text);

test("lists the tools after search and execute, with their views", async () => {
  const client = await connect();
  const { tools } = await client.listTools();
  assert.deepEqual(tools.map((t) => t.name), ["search", "execute", "show_whoami", "apply_plan_change", "failing", "verbose"]);
  assert.deepEqual(tools[2]!._meta, { ui: { resourceUri: "ui://acme-mcp/whoami" } });
  assert.deepEqual(tools[3]!._meta, { ui: { visibility: ["app"] } });
  assert.equal(tools[4]!._meta, undefined);
  await client.close();
});

test("serves the views as MCP Apps resources", async () => {
  const client = await connect();
  const { resources } = await client.listResources();
  assert.deepEqual(resources.map((r) => [r.uri, r.mimeType]), [["ui://acme-mcp/whoami", APP_MIME_TYPE]]);
  const { contents } = await client.readResource({ uri: "ui://acme-mcp/whoami" });
  assert.equal((contents[0] as { text: string }).text, "<!doctype html><title>whoami</title>");
  assert.equal(contents[0]!.mimeType, APP_MIME_TYPE);
  assert.deepEqual(contents[0]!._meta, { ui: { csp: { connectDomains: ["https://api.acme.test"] }, prefersBorder: true } });
  await client.close();
});

test("a tool calls the API with the request's key, its input validated", async () => {
  const client = await connect();
  const result = await client.callTool({ name: "show_whoami", arguments: { shout: true } });
  assert.equal(text(result), "SK_TEST");
  assert.deepEqual(result.structuredContent, { who: "sk_test" });
  const invalid = await client.callTool({ name: "show_whoami", arguments: { shout: "yes" } });
  assert.equal(invalid.isError, true);
  await client.close();
});

test("a tool's failure, its text past the limit, and its writes on a read-only server are errors", async () => {
  const client = await connect({ readOnly: true });
  const failed = await client.callTool({ name: "failing", arguments: {} });
  assert.equal(failed.isError, true);
  assert.deepEqual(JSON.parse(text(failed)), { error: { message: "not found", status: 404, body: { code: "missing" } } });
  const long = await client.callTool({ name: "verbose", arguments: {} });
  assert.equal(long.isError, true);
  assert.match(text(long), /200 characters of text, more than the 100/);
  const write = await client.callTool({ name: "apply_plan_change", arguments: { id: "plan_1" } });
  assert.equal(write.isError, true);
  assert.match(text(write), /POST \/plans\/plan_1: this server is read-only/);
  await client.close();
});

test("execute refuses the operations denied to it, saying what to use instead", async () => {
  const client = await connect();
  const result = await client.callTool({ name: "execute", arguments: { code: "return await client.plans.change('plan_1');" } });
  assert.equal(result.isError, true);
  assert.match(text(result), /client\.plans\.change is not run by execute: use preview_plan_change/);
  await client.close();
});

test("refuses options that would only fail at a call", () => {
  assert.throws(() => createHandler(api, { ...options, tools: [whoami, whoami] }), /show_whoami is declared twice/);
  assert.throws(() => createHandler(api, { ...options, tools: [{ ...whoami, name: "search" }] }), /search is declared twice/);
  assert.throws(() => createHandler(api, { ...options, apps: [] }), /shows the app whoami, which apps does not declare/);
  assert.throws(() => createHandler(api, { ...options, deny: { "plans.chnage": "" } }), /deny: plans.chnage is not an operation/);
});
