import { strict as assert } from "node:assert";
import { test } from "node:test";
import { wrap } from "../build/wrap.js";
import { toSchema, type Obj } from "../build/spec.js";
import { assemble } from "../build/reference.js";
import { convertPage, importMintlify } from "../mintlify/import.js";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

test("wrap hugs a lone object argument", () => {
  assert.equal(
    wrap('const customer = await client.customers.create({ currency: "EUR", name: "Acme Corporation" });', "typescript"),
    'const customer = await client.customers.create({\n  currency: "EUR",\n  name: "Acme Corporation",\n});',
  );
});

test("wrap leaves short lines and strings alone", () => {
  assert.equal(wrap('client.customers.retrieve("a, (b)")', "typescript"), 'client.customers.retrieve("a, (b)")');
});

test("wrap puts one builder call per line", () => {
  const out = wrap('var plan = client.plans().create(PlanCreateRequest.builder().name("Pro").currency("EUR").build());', "java");
  assert.match(out, /\n {8}\.name\("Pro"\)\n {8}\.currency\("EUR"\)\n/);
});

test("wrap keeps a single blank line after imports", () => {
  assert.equal(wrap('import os\n\nclient = Meteroid()', "python"), "import os\n\nclient = Meteroid()");
});

test("toSchema turns 3.1 null unions into nullable", () => {
  const spec = { openapi: "3.1.0" };
  assert.deepEqual(toSchema(spec, { type: ["string", "null"] }), { type: "string", nullable: true });
  assert.deepEqual(toSchema(spec, { oneOf: [{ $ref: "#/components/schemas/Address" }, { type: "null" }] }), {
    ref: "Address",
    nullable: true,
  });
});

test("convertPage maps frontmatter and imports the components used", () => {
  const out = convertPage('---\ntitle: Hi\nsidebarTitle: Short\n---\n<Note>x</Note>\n\n```\n<Card>\n```\n', []);
  assert.match(out, /^---\ntitle: Hi\nsidebar:\n {2}label: Short\n---/);
  assert.match(out, /import \{ Note \} from "perseid-docs\/mintlify";/);
});

test("convertPage keeps the sidebar of a frame page, not of a custom one", () => {
  const frame = convertPage("---\ntitle: Home\nmode: frame\n---\n<div>x</div>\n", []);
  assert.doesNotMatch(frame, /template: splash/);
  assert.match(frame, /tableOfContents: false/);
  assert.match(frame, /<div class="pd-frame-page" \/>/);
  assert.match(convertPage("---\ntitle: Land\nmode: custom\n---\nx\n", []), /template: splash/);
});

test("import-mintlify keeps every OpenAPI tab, the redirects and the snippets", async () => {
  const from = mkdtempSync(join(tmpdir(), "mint-"));
  const to = mkdtempSync(join(tmpdir(), "site-"));
  const spec = (v: string) => JSON.stringify({ openapi: "3.1.0", info: { title: "Acme", version: v }, paths: {} });
  writeFileSync(join(from, "v2.json"), spec("2"));
  writeFileSync(join(from, "v1.json"), spec("1"));
  mkdirSync(join(from, "snippets"));
  writeFileSync(join(from, "snippets", "badge.jsx"), "export const Badge = () => <span>new</span>;\n");
  writeFileSync(join(from, "home.mdx"), '---\ntitle: Home\n---\nimport { Badge } from "/snippets/badge.jsx";\n\n<Badge />\n');
  writeFileSync(join(from, "CONTRIBUTING.md"), "# Contributing\n");
  writeFileSync(
    join(from, "docs.json"),
    JSON.stringify({
      name: "Acme",
      navigation: { tabs: [{ tab: "Docs", pages: ["home"] }, { tab: "API", openapi: "v2.json" }, { tab: "API v1 (legacy)", openapi: "v1.json" }] },
      redirects: [{ source: "/old", destination: "/home" }, { source: "/blog/:slug*", destination: "/" }],
    }),
  );
  const result = await importMintlify(from, to);
  const config = readFileSync(join(to, "astro.config.mjs"), "utf8");
  assert.equal(result.pages, 1);
  assert.deepEqual(result.references, [{ id: "v1", openapi: "v1.json" }]);
  assert.match(config, /id: "v1", label: "API v1 \(legacy\)", api: "api-v1", operationsBase: "api-reference", legacy: true/);
  assert.match(config, /items: "reference:v1"/);
  assert.match(config, /"\/old": "\/"/);
  assert.match(config, /react\(\)/);
  assert.ok(existsSync(join(to, "api-v1", "openapi.json")));
  assert.ok(existsSync(join(to, "snippets", "badge.jsx")));
  assert.ok(result.warnings.some((w) => w.includes("/blog/:slug*")));
  assert.match(readFileSync(join(to, "package.json"), "utf8"), /"@astrojs\/react"/);
});

test("convertPage reads a bare string frontmatter as the title", () => {
  assert.match(convertPage("---\nQuotes\n---\n\nBody\n", []), /^---\ntitle: Quotes\n---/);
});

test("wrap keeps imports whole and separates them from the call", () => {
  assert.equal(
    wrap('use acme::models::{CustomerCreateRequest, CustomTaxRate};\nlet c = client.customers().create(x).await?;', "rust"),
    "use acme::models::{CustomerCreateRequest, CustomTaxRate};\n\nlet c = client.customers().create(x).await?;",
  );
});

test("wrap leaves loop headers whole", () => {
  const loop = "for await (const customer of client.customers.list({ perPage: 100 })) {";
  assert.equal(wrap(loop, "typescript"), loop);
});

test("curl fills path parameters with the spec's examples", () => {
  const spec = {
    openapi: "3.1.0",
    info: { title: "Acme", version: "1" },
    paths: {
      "/things/{id}/{other}": {
        get: {
          operationId: "getThing",
          parameters: [
            { name: "id", in: "path", required: true, schema: { $ref: "#/components/schemas/ThingId" } },
            { name: "other", in: "path", required: true, schema: { type: "string" } },
          ],
          responses: { "200": { description: "ok" } },
        },
      },
    },
    components: { schemas: { ThingId: { type: "string", example: "thing_1" } } },
  };
  const curl = assemble(spec as unknown as Obj, undefined, { baseUrl: "https://x" }).groups[0]!.operations[0]!.samples.curl!;
  assert.match(curl, /"https:\/\/x\/things\/thing_1\/\{other\}"/);
});
