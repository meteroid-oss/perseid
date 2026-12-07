// An SDK generated with `runtime = "browser"`: no header a CORS preflight would have to allow
// beyond those of the API, and a token provider asked again, with the token refused, on a 401.
import assert from "node:assert/strict";
import { after, describe, it } from "node:test";
import { generate } from "./_sdk.mjs";

const SPEC = `
openapi: 3.1.0
info: { title: Shop, version: "1" }
security: [{ token: [] }]
paths:
  /cart:
    get:
      operationId: get_cart
      tags: [Cart]
      responses:
        "200": { description: ok, content: { application/json: { schema: { $ref: '#/components/schemas/Basket' } } } }
components:
  securitySchemes:
    token: { type: http, scheme: bearer }
  schemas:
    Basket:
      type: object
      required: [items]
      properties: { items: { type: integer } }
`;

function server(statuses) {
  const calls = [];
  const fetch = async (url, init) => {
    const headers = Object.fromEntries(new Headers(init.headers).entries());
    calls.push({ url: String(url), headers });
    const status = statuses.shift() ?? 200;
    const body = status === 200 ? { items: 2 } : { code: "token_expired" };
    return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
  };
  return { calls, fetch };
}

describe("browser runtime", async () => {
  const { sdk, cleanup } = await generate(undefined, { name: "Shop", text: SPEC, settings: 'runtime = "browser"\n' });
  after(cleanup);

  it("sends no user agent, request id or retry count", async () => {
    const { calls, fetch } = server([200]);
    const shop = new sdk.Shop({ fetch, tokenProvider: () => "t1" });
    assert.equal((await shop.cart.retrieve()).items, 2);
    const sent = Object.keys(calls[0].headers);
    assert.ok(!sent.includes("user-agent"), sent.join());
    assert.ok(!sent.some((name) => name.endsWith("-req-id") || name.endsWith("retry-count")), sent.join());
    assert.equal(calls[0].headers.authorization, "Bearer t1");
  });

  it("asks the token provider again with the token a 401 refused", async () => {
    const { calls, fetch } = server([401, 200]);
    const requests = [];
    const shop = new sdk.Shop({
      fetch,
      tokenProvider: (request) => {
        requests.push(request);
        return requests.length === 1 ? "old" : "new";
      },
    });
    assert.equal((await shop.cart.retrieve()).items, 2);
    assert.deepEqual(requests, [{}, { rejected: "old" }]);
    assert.deepEqual(calls.map((c) => c.headers.authorization), ["Bearer old", "Bearer new"]);
  });

  it("reaches one resource from a context, without the client", async () => {
    const { calls, fetch } = server([200]);
    const cart = new sdk.Cart(sdk.createShopContext({ fetch, tokenProvider: () => "t1" }));
    assert.equal((await cart.retrieve()).items, 2);
    assert.equal(calls[0].headers.authorization, "Bearer t1");
  });
});
