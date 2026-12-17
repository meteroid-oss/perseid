// The e2e fixture's own tools, copied over the scaffold's src/tools.ts by run.sh.
import { defineTool, z, type App, type Tool } from "perseid-mcp";

import { api } from "./generated/api.js";

type Client = ReturnType<typeof api.client>;

const showThing = defineTool(api, {
  name: "show_thing",
  description: "Shows a thing",
  inputSchema: z.object({ id: z.string() }),
  annotations: { readOnlyHint: true },
  app: "thing",
  async handler({ id }, { client }) {
    const thing = await client.things.retrieve(id);
    return { content: [{ type: "text", text: thing.name }], structuredContent: { thing } };
  },
});

const createThing = defineTool(api, {
  name: "create_thing",
  description: "Creates the thing the user approved in the view",
  inputSchema: z.object({ name: z.string() }),
  visibility: ["app"],
  async handler({ name }, { client }) {
    const thing = await client.things.create({ name });
    return { content: [{ type: "text", text: thing.id }] };
  },
});

export const tools: Tool<Client, any>[] = [showThing, createThing];

export const apps: App[] = [{ name: "thing", html: "<!doctype html><title>thing</title>", prefersBorder: false }];

export const deny: Record<string, string> = { "things.delete": "the user approves it in show_thing's view" };
