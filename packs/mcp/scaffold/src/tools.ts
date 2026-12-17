// The server's own tools next to search and execute, and the MCP Apps views they show results in.
// Yours: `perseid-mcp mcpb` lists these tools in the bundle's manifest too.
import type { App, Tool } from "perseid-mcp";

import type { api } from "./generated/api.js";

type Client = ReturnType<typeof api.client>;

/** `defineTool(api, { name, description, inputSchema: z.object({ ... }), handler })`. */
export const tools: Tool<Client, any>[] = [];

/** `{ name, html }`: one HTML document, served as ui://<server>/<name>. */
export const apps: App[] = [];

/** Operations execute refuses, by accessor, each with what to use instead. */
export const deny: Record<string, string> = {};
