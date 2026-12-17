// Tools of the server's own next to `search` and `execute`, and the MCP Apps views they show
// their results in (the `io.modelcontextprotocol/ui` extension).
import type { CallToolResult, McpServer, ToolAnnotations } from "@modelcontextprotocol/server";
import type { z } from "zod";

import { describe, METHOD_OVERRIDES } from "./sandbox/index.js";
import type { Api } from "./server.js";

/** What a tool's handler is given. */
export interface ToolContext<C> {
  /** The SDK's client, calling the API with the request's credentials. */
  client: C;
  /** Whether the server is read-only: then `client` refuses every request but GET and HEAD. */
  readOnly: boolean;
}

export interface Tool<C = object, I extends z.ZodObject = z.ZodObject> {
  name: string;
  title?: string;
  description: string;
  inputSchema: I;
  outputSchema?: z.ZodObject;
  annotations?: ToolAnnotations;
  /** The `name` of the app of `apps` that shows the result, in hosts with MCP Apps. */
  app?: string;
  /** Who calls it in hosts with MCP Apps: `["app"]` hides it from the model, for a tool only its
   * view calls, such as applying what the user approved. Both by default. */
  visibility?: ("model" | "app")[];
  /** Its result: `content` is what the model reads, and all that hosts without MCP Apps show;
   * `structuredContent` goes to the view. A thrown error becomes an `isError` result. */
  handler(input: z.infer<I>, context: ToolContext<C>): Promise<CallToolResult>;
}

/** A tool over `api`'s client: `defineTool(api, { name, description, inputSchema, handler })`. */
export function defineTool<C, I extends z.ZodObject>(_api: Api<C>, tool: Tool<C, I>): Tool<C, I> {
  return tool;
}

/** An MCP Apps view, served as `ui://<server>/<name>`: one HTML document, scripts and styles
 * inlined. */
export interface App {
  name: string;
  title?: string;
  description?: string;
  html: string;
  /** The origins it may reach: none by default. */
  csp?: { connectDomains?: string[]; resourceDomains?: string[]; frameDomains?: string[]; baseUriDomains?: string[] };
  permissions?: { camera?: object; microphone?: object; geolocation?: object; clipboardWrite?: object };
  /** Its own sandbox origin, in the format the host gives. */
  domain?: string;
  prefersBorder?: boolean;
}

export const APP_MIME_TYPE = "text/html;profile=mcp-app";

export interface Extras<C> {
  tools?: Tool<C, any>[];
  apps?: App[];
}

/** Throws on what would only fail at a call: a name taken twice, an app no one declares. */
export function checkExtras<C>({ tools = [], apps = [] }: Extras<C>): void {
  const taken = new Set(["search", "execute"]);
  for (const tool of tools) {
    if (taken.has(tool.name)) throw new Error(`the tool ${tool.name} is declared twice, or is one of search and execute`);
    taken.add(tool.name);
  }
  const names = new Set<string>();
  for (const app of apps) {
    if (names.has(app.name)) throw new Error(`the app ${app.name} is declared twice`);
    names.add(app.name);
  }
  for (const tool of tools) {
    if (tool.app !== undefined && !names.has(tool.app)) throw new Error(`the tool ${tool.name} shows the app ${tool.app}, which apps does not declare`);
  }
}

/** `ui://acme-mcp/<name>`, without the npm scope of the server's package. */
export function appUri<C>(api: Api<C>, name: string): string {
  return `ui://${api.server.replace(/^@[^/]+\//, "")}/${name}`;
}

export interface Binding {
  apiKey?: string;
  baseURL?: string;
  readOnly: boolean;
  maxChars: number;
}

export function registerExtras<C>(server: McpServer, api: Api<C>, extras: Extras<C>, binding: Binding): void {
  for (const app of extras.apps ?? []) {
    const uri = appUri(api, app.name);
    const ui = { csp: app.csp, permissions: app.permissions, domain: app.domain, prefersBorder: app.prefersBorder };
    const _meta = { ui: JSON.parse(JSON.stringify(ui)) };
    server.registerResource(app.name, uri, { title: app.title, description: app.description, mimeType: APP_MIME_TYPE, _meta }, async () => ({
      contents: [{ uri, mimeType: APP_MIME_TYPE, text: app.html, _meta }],
    }));
  }
  for (const tool of extras.tools ?? []) {
    const ui = {
      ...(tool.app !== undefined && { resourceUri: appUri(api, tool.app) }),
      ...(tool.visibility && { visibility: tool.visibility }),
    };
    server.registerTool(
      tool.name,
      {
        title: tool.title,
        description: tool.description,
        inputSchema: tool.inputSchema,
        outputSchema: tool.outputSchema,
        annotations: tool.annotations,
        _meta: Object.keys(ui).length ? { ui } : undefined,
      },
      async (input: unknown) => {
        const fetch = binding.readOnly ? readOnlyFetch : undefined;
        const client = api.client({ apiKey: binding.apiKey, baseURL: binding.baseURL, fetch });
        let result: CallToolResult;
        try {
          result = await tool.handler(input as z.infer<z.ZodObject>, { client, readOnly: binding.readOnly });
        } catch (error) {
          return failure(describe(error));
        }
        const chars = result.content.reduce((n, block) => n + (block.type === "text" ? block.text.length : 0), 0);
        if (chars > binding.maxChars) {
          const error = `${tool.name} returned ${chars} characters of text, more than the ${binding.maxChars} this server returns`;
          return failure(error);
        }
        return result;
      },
    );
  }
}

function failure(error: unknown): CallToolResult {
  return { content: [{ type: "text", text: JSON.stringify({ error }) }], isError: true };
}

/** `fetch` refusing every request but GET and HEAD, as `execute` does on a read-only server. */
export const readOnlyFetch: typeof fetch = async (input, init) => {
  const request = new Request(input, init);
  if (request.method !== "GET" && request.method !== "HEAD") {
    throw new Error(`${request.method} ${new URL(request.url).pathname}: this server is read-only`);
  }
  const headers = new Headers(request.headers);
  for (const name of METHOD_OVERRIDES) headers.delete(name);
  return fetch(new Request(request, { headers }));
};
