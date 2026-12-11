import { readFileSync } from "node:fs";
import {
  flatten,
  languageCss,
  renderGroup,
  renderIntro,
  renderLanguageSwitcher,
  renderModel,
  renderModelIndex,
  renderWebhook,
  renderWebhookIndex,
  renderOperation,
  type Group,
  type Highlighter,
  type Operation,
  type Reference,
  type RenderOptions,
  type Webhook,
} from "../reference/index.js";
import { shikiHighlighter } from "../highlight.js";
import { assemble, kebab } from "../build/reference.js";
import { parseSpec } from "../build/spec.js";
import type { DocsData } from "../build/data.js";

/** Where the reference comes from: a `reference.json` `perseid-docs build` wrote, or the spec
 * and docs data the orchestrator writes in the docs repository's `api/` folder. */
export type ReferenceSource = string | { spec: string; data?: string };

/** How the site's URLs look: Astro's `base` and `trailingSlash`. */
export interface UrlFormat {
  base: string;
  trailingSlash: "always" | "never" | "ignore";
}

const DEFAULT_FORMAT: UrlFormat = { base: "/", trailingSlash: "ignore" };

export interface ReferenceRoutes {
  reference: Reference;
  /** URL prefix of the reference, under the site's base: `api-reference`. */
  base: string;
  format: UrlFormat;
  /** Route slug of each group under the base, by group id. */
  groupSlugs: Map<string, string>;
  /** Path of each operation under the site's base, by operation slug. */
  opPaths: Map<string, string>;
  /** Path of each webhook under the site's base, by event name. */
  webhookPaths: Map<string, string>;
  /** Whether each model has a page; without, types are expanded where they are used. */
  models: boolean;
}

/** Where a reference's operation and webhook pages go when not under its own base. */
export interface RouteOptions {
  /** The folder of its operations and webhooks, such as another reference's base: Mintlify files
   * the operations of every OpenAPI tab under `api-reference`. */
  operationsBase?: string;
  /** Paths a reference listed earlier has: an operation that would take one goes under the
   * reference's own base instead, as Mintlify gives such a URL to the first tab. */
  claimed?: string[];
  /** `false`: no page per model, nor their index. Operations show each type's fields inline,
   * at every depth, as Scalar and Stripe do. */
  models?: boolean;
  /** The language shown until the reader picks one, such as `curl` or `typescript`. */
  language?: string;
}

export type Route =
  | { kind: "intro" }
  | { kind: "group"; group: string }
  | { kind: "operation"; group: string; op: string }
  | { kind: "models" }
  | { kind: "webhooks" }
  | { kind: "webhook"; webhook: string }
  | { kind: "model"; model: string };

/** The site URL of `path`, a path under the site's base. */
export function formatHref(path: string, format: UrlFormat = DEFAULT_FORMAT): string {
  const prefix = format.base.replace(/\/+$/, "");
  const clean = path.replace(/^\/+|\/+$/g, "");
  if (!clean) return format.trailingSlash === "never" ? prefix || "/" : `${prefix}/`;
  return `${prefix}/${clean}${format.trailingSlash === "never" ? "" : "/"}`;
}

/** The site URL of the Markdown twin of `path`. */
export function markdownHref(path: string, format: UrlFormat = DEFAULT_FORMAT): string {
  return `${format.base.replace(/\/+$/, "")}/${path.replace(/^\/+|\/+$/g, "") || "index"}.md`;
}

/** Mintlify's `prepareStringToBeValidFilename`: the file name, so the URL, of its page for an
 * operation or a webhook. Characters a URL path can't hold as they are are dropped. */
export function mintlifySlug(text: string | undefined): string | undefined {
  if (!text) return undefined;
  return text
    .replaceAll(" ", "-")
    .replace(/\{.*?\}/g, "-")
    .replace(/^-/, "")
    .replace(/-$/, "")
    .replace(/[{}(),.'\n/]/g, "")
    .replaceAll(/--/g, "-")
    .toLowerCase()
    .replace(/[?#%\\"<>|^`]/g, "");
}

const cache = new Map<string, ReferenceRoutes>();

export function readReference(source: ReferenceSource): Reference {
  return typeof source === "string"
    ? (JSON.parse(readFileSync(source, "utf8")) as Reference)
    : assemble(
        parseSpec(readFileSync(source.spec, "utf8"), source.spec),
        source.data ? (JSON.parse(readFileSync(source.data, "utf8")) as DocsData) : undefined,
      );
}

/** Routes are Mintlify's, so links to a Mintlify reference keep working:
 * `/<base>/<tag>/<summary>` for an operation (`<method>-<path>` without a summary), and
 * `/<base>/<tag>/<summary>` for a webhook, numbered within the reference as Mintlify does. */
export function loadRoutes(
  source: ReferenceSource,
  base: string,
  format: UrlFormat = DEFAULT_FORMAT,
  options: RouteOptions = {},
): ReferenceRoutes {
  const key = JSON.stringify([source, base, format, options.operationsBase, options.claimed?.length, options.models, options.language]);
  const hit = cache.get(key);
  if (hit) return hit;
  const reference = readReference(source);
  // The first language is the one shown until the reader picks one.
  const first = reference.languages.findIndex((l) => l.id === options.language);
  if (first > 0) reference.languages.unshift(...reference.languages.splice(first, 1));
  const own = trimSlashes(base);
  const ops = trimSlashes(options.operationsBase ?? own);
  const claimed = new Set(options.claimed ?? []);
  const groupSlugs = new Map<string, string>();
  const opPaths = new Map<string, string>();
  const webhookPaths = new Map<string, string>();
  const taken = new Set<string>([`${own}/models`, `${own}/webhooks`]);
  const claim = (path: string, first: number) => {
    let slug = path;
    for (let i = first; taken.has(slug) || claimed.has(slug); i++) slug = `${path}-${i}`;
    taken.add(slug);
    return slug;
  };
  // Mintlify numbers within one spec: what an earlier reference holds moves under this one's base.
  const place = (folder: string, name: string) => {
    let path = `${ops}/${folder ? `${folder}/` : ""}${name}`;
    for (let i = 1; taken.has(path); i++) path = `${ops}/${folder ? `${folder}/` : ""}${name}-${i}`;
    taken.add(path);
    return claimed.has(path) && ops !== own ? claim(`${own}/${path.slice(ops.length + 1)}`, 1) : claimed.has(path) ? claim(path, 1) : path;
  };
  const byId = new Map(reference.groups.map((g) => [g.id, g]));
  const root = (g: Group): Group => (g.parent && byId.has(g.parent) ? root(byId.get(g.parent)!) : g);
  const roots = reference.groups.filter((g) => root(g) === g);
  for (const group of roots) groupSlugs.set(group.id, claim(`${own}/${mintlifySlug(group.title) || group.id}`, 2).slice(own.length + 1));
  // A docs model written before summaries were kept names operations by title.
  const summaries = reference.groups.some((g) => g.operations.some((op) => op.summary !== undefined));
  for (const group of reference.groups) {
    // A sub-resource's operations live under its root's URL, unless their tag names another.
    const fallback = groupSlugs.get(root(group).id)!;
    for (const op of group.operations) {
      const summary = summaries ? op.summary : op.title;
      const name = mintlifySlug(summary) || `${op.method.toLowerCase()}-${mintlifySlug(op.path)}`;
      opPaths.set(op.slug, place(op.tag !== undefined ? mintlifySlug(op.tag) ?? "" : fallback, name));
    }
  }
  for (const group of reference.groups.filter((g) => root(g) !== g)) {
    groupSlugs.set(group.id, claim(`${own}/${groupSlugs.get(root(group).id)}/${kebab(group.title) || group.id}`, 2).slice(own.length + 1));
  }
  for (const webhook of reference.webhooks ?? []) {
    const name = mintlifySlug(webhook.summary) || mintlifySlug(webhook.name) || webhook.slug;
    webhookPaths.set(webhook.name, place((webhook.tag !== undefined ? mintlifySlug(webhook.tag) : undefined) || "webhooks", name));
  }
  const routes = { reference, base: own, format, groupSlugs, opPaths, webhookPaths, models: options.models !== false };
  cache.set(key, routes);
  return routes;
}

const trimSlashes = (path: string) => path.replace(/^\/+|\/+$/g, "");

/** Paths under the site's base, without slashes around them. */
export const introPath = (r: ReferenceRoutes) => r.base;
export const groupPath = (r: ReferenceRoutes, group: Group) => `${r.base}/${r.groupSlugs.get(group.id)}`;
export const operationPath = (r: ReferenceRoutes, op: Operation) => r.opPaths.get(op.slug)!;
export const webhookPath = (r: ReferenceRoutes, webhook: Webhook) => r.webhookPaths.get(webhook.name)!;
export const modelPath = (r: ReferenceRoutes, name: string) => `${r.base}/models/${encodeURIComponent(name)}`;

export function groupHref(r: ReferenceRoutes, group: Group): string {
  return formatHref(groupPath(r, group), r.format);
}

export function operationHref(r: ReferenceRoutes, op: Operation, _group?: Group): string {
  return formatHref(operationPath(r, op), r.format);
}

export function webhookHref(r: ReferenceRoutes, webhook: Webhook): string {
  return formatHref(webhookPath(r, webhook), r.format);
}

export function modelHref(r: ReferenceRoutes, name: string): string {
  return formatHref(modelPath(r, name), r.format);
}

/** Every page of the reference, by its path under the site's base. */
export function pages(r: ReferenceRoutes): { path: string; route: Route }[] {
  const out: { path: string; route: Route }[] = [{ path: r.base, route: { kind: "intro" } }];
  for (const group of r.reference.groups) {
    out.push({ path: groupPath(r, group), route: { kind: "group", group: group.id } });
    for (const op of group.operations) {
      out.push({ path: operationPath(r, op), route: { kind: "operation", group: group.id, op: op.slug } });
    }
  }
  const webhooks = r.reference.webhooks ?? [];
  if (webhooks.length) out.push({ path: `${r.base}/webhooks`, route: { kind: "webhooks" } });
  for (const w of webhooks) out.push({ path: webhookPath(r, w), route: { kind: "webhook", webhook: w.name } });
  if (!r.models) return out;
  if (Object.keys(r.reference.models).length) out.push({ path: `${r.base}/models`, route: { kind: "models" } });
  for (const name of Object.keys(r.reference.models)) {
    out.push({ path: `${r.base}/models/${name}`, route: { kind: "model", model: name } });
  }
  return out;
}

/** The pages of a reference under `base` alone, as Astro's `getStaticPaths` wants them. */
export function staticPaths(r: ReferenceRoutes): { params: { slug: string | undefined }; props: { route: Route } }[] {
  return pages(r)
    .filter((p) => p.path === r.base || p.path.startsWith(`${r.base}/`))
    .map((p) => ({ params: { slug: p.path.slice(r.base.length + 1) || undefined }, props: { route: p.route } }));
}

const METHOD_VARIANT: Record<string, string> = {
  get: "note",
  post: "success",
  put: "caution",
  patch: "caution",
  delete: "danger",
};

/** The reference's Starlight sidebar: one group per resource, collapsed but for the first, methods
 * as badges. */
function sidebarGroup(r: ReferenceRoutes, group: Group, open = false): object {
  return {
    label: group.title,
    collapsed: !open,
    items: [
      ...group.operations.map((op) => ({
        label: op.title,
        link: `/${operationPath(r, op)}`,
        badge: { text: op.method === "delete" ? "DEL" : op.method.toUpperCase(), variant: METHOD_VARIANT[op.method] ?? "default" },
        attrs: { class: `pd-op pd-op-${op.method}` },
      })),
      ...r.reference.groups.filter((g) => g.parent === group.id).map((g) => sidebarGroup(r, g)),
    ],
  };
}

export function sidebar(r: ReferenceRoutes): object[] {
  return [
    { label: "Introduction", link: `/${introPath(r)}` },
    ...r.reference.groups.filter((g) => !g.parent).map((group, i) => sidebarGroup(r, group, i === 0)),
    ...(r.reference.webhooks?.length
      ? [{
          label: "Webhooks",
          collapsed: true,
          items: [
            { label: "All events", link: `/${r.base}/webhooks` },
            ...r.reference.webhooks.map((w) => ({ label: w.name, link: `/${webhookPath(r, w)}`, attrs: { class: "pd-op pd-webhook" } })),
          ],
        }]
      : []),
    ...(r.models && Object.keys(r.reference.models).length ? [{ label: "Models", link: `/${r.base}/models` }] : []),
  ];
}

let highlighter: Promise<Highlighter> | undefined;
let assets: { css: string; script: string } | undefined;

/** The viewer's stylesheet and script, at paths the integration resolved: this module runs bundled. */
export interface AssetPaths {
  css: string;
  script: string;
}

function referenceAssets(paths: AssetPaths) {
  assets ??= { css: readFileSync(paths.css, "utf8"), script: readFileSync(paths.script, "utf8") };
  return assets;
}

export interface RenderedRoute {
  title: string;
  description?: string;
  html: string;
  /** The stylesheet of the reference and the rules hiding unselected languages. */
  css: string;
  script: string;
  toolbar: string;
  /** The servers try-it sends requests to, as JSON. */
  servers: string;
}

export async function renderRoute(r: ReferenceRoutes, route: Route, paths: AssetPaths): Promise<RenderedRoute> {
  highlighter ??= shikiHighlighter();
  const options: RenderOptions = {
    highlight: await highlighter,
    modelHref: r.models ? (name) => modelHref(r, name) : null,
    operationHref: (op, group) => operationHref(r, op, group),
    groupHref: (group) => groupHref(r, group),
    webhookHref: (webhook) => webhookHref(r, webhook),
  };
  const { reference } = r;
  const { css, script } = referenceAssets(paths);
  const common = {
    css: `${css}\n${languageCss(reference)}`,
    script,
    toolbar: renderLanguageSwitcher(reference),
    servers: JSON.stringify(reference.servers.map((s) => s.url)),
  };
  switch (route.kind) {
    case "intro":
      return { ...common, title: `${reference.title} API`, html: renderIntro(reference, options) };
    case "group": {
      const group = reference.groups.find((g) => g.id === route.group)!;
      const html = renderGroup({ ...group, operations: [] }, reference, options).replace(
        /<div class="pr-card-body pr-endpoint-list">/,
        `<div class="pr-card-body pr-endpoint-list">${group.operations
          .map((op) => `<a class="pr-endpoint" href="${operationHref(r, op, group)}"><span class="pr-method pr-m-${op.method}">${op.method.toUpperCase()}</span><span class="pd-endpoint-title">${escapeHtml(op.title)}</span><code>${escapeHtml(op.path)}</code></a>`)
          .join("")}`,
      );
      const overview = `<div class="pd-group-ops">${group.operations
        .map((op) => `<a class="pd-group-op" href="${operationHref(r, op, group)}"><span class="pd-group-op-title">${escapeHtml(op.title)}</span>${op.description ? `<span class="pd-group-op-desc">${escapeHtml(firstSentence(op.description))}</span>` : ""}</a>`)
        .join("")}</div>`;
      const withOverview = html.replace(/(<div class="pr-group-intro">[\s\S]*?)(<\/div>\n<div class="pr-card pr-endpoints")/, `$1${overview}$2`);
      return { ...common, title: group.title, ...(group.description ? { description: firstSentence(group.description) } : {}), html: withOverview };
    }
    case "operation": {
      const group = reference.groups.find((g) => g.id === route.group)!;
      const op = group.operations.find((o) => o.slug === route.op)!;
      return {
        ...common,
        title: op.title,
        ...(op.description ? { description: firstSentence(op.description) } : {}),
        html: renderOperation(op, group, reference, options),
      };
    }
    case "webhooks":
      return { ...common, title: "Webhooks", description: `The events the ${reference.title} API sends to your endpoint.`, html: renderWebhookIndex(reference, options) };
    case "webhook": {
      const webhook = reference.webhooks!.find((w) => w.name === route.webhook)!;
      return {
        ...common,
        title: webhook.name,
        ...(webhook.description ? { description: firstSentence(webhook.description) } : {}),
        html: renderWebhook(webhook, reference, options),
      };
    }
    case "models":
      return { ...common, title: "Models", description: `The objects the ${reference.title} API takes and returns.`, html: renderModelIndex(reference, options) };
    case "model": {
      const model = reference.models[route.model]!;
      return { ...common, title: model.name, html: renderModel(model, reference, options) };
    }
  }
}

function firstSentence(text: string): string {
  return text.split(/\n\n|(?<=\.)\s/)[0]!.replace(/[`*_]/g, "").slice(0, 200);
}

function escapeHtml(s: string) {
  return s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);
}

export interface MarkdownPage {
  /** The page's URL path without slashes around it: `.md` appended gives the Markdown's. */
  path: string;
  title: string;
  description?: string;
  text: string;
  kind: Route["kind"];
}

export interface MarkdownOptions {
  /** Keeps the samples of these languages only, such as `["curl"]`. */
  languages?: string[];
  /** Leaves out the types and response examples of operations, and lists their errors in a line each. */
  compact?: boolean;
}

/** The reference's pages as Markdown: one per operation and per group, and the introduction. */
export function markdownPages(r: ReferenceRoutes, options: MarkdownOptions = {}): MarkdownPage[] {
  const { reference } = r;
  const pages: MarkdownPage[] = [];
  const sdk = reference.languages.filter((l) => l.id !== "curl");
  pages.push({
    kind: "intro",
    path: r.base,
    title: `${reference.title} API`,
    text: [
      `# ${reference.title} API`,
      reference.description ?? "",
      `Base URL: \`${reference.servers[0]?.url ?? ""}\``,
      ...sdk.map((l) => `## ${l.label}${l.version ? ` (${l.version})` : ""}\n\n\`\`\`sh\n${l.install ?? ""}\n\`\`\`\n\n\`\`\`${l.grammar}\n${l.setup ?? ""}\n\`\`\``),
    ]
      .filter(Boolean)
      .join("\n\n"),
  });
  for (const group of reference.groups) {
    pages.push({
      kind: "group",
      path: groupPath(r, group),
      title: group.title,
      ...(group.description ? { description: firstSentence(group.description) } : {}),
      text: [
        `# ${group.title}`,
        group.description ?? "",
        group.operations.map((op) => `- [${op.title}](${markdownHref(operationPath(r, op), r.format)}): \`${op.method.toUpperCase()} ${op.path}\``).join("\n"),
      ]
        .filter(Boolean)
        .join("\n\n"),
    });
    for (const op of group.operations) {
      pages.push({
        kind: "operation",
        path: operationPath(r, op),
        title: op.title,
        ...(op.description ? { description: firstSentence(op.description) } : {}),
        text: operationMarkdown(r, op, options),
      });
    }
  }
  const webhooks = reference.webhooks ?? [];
  const webhookText = (w: Webhook, level: string) => {
    const schema = w.body?.schema.ref ? w.body.schema.ref : w.body ? mdType(w.body.schema) : "";
    return [`${level} ${w.name}`, w.description ?? "", schema ? `Payload: ${schema}` : ""].filter(Boolean).join("\n\n");
  };
  if (webhooks.length) {
    pages.push({ kind: "webhooks", path: `${r.base}/webhooks`, title: "Webhooks", text: ["# Webhooks", ...webhooks.map((w) => webhookText(w, "##"))].join("\n\n") });
  }
  for (const w of webhooks) pages.push({ kind: "webhook", path: webhookPath(r, w), title: w.name, text: `${webhookText(w, "#")}\n` });
  const models = Object.values(reference.models)
    .sort((a, b) => a.name.localeCompare(b.name))
    .map((m) => ({ name: m.name, text: modelMarkdown({ ...m, schema: flatten(m.schema, reference.models) }) }));
  if (!r.models) return pages;
  if (models.length) {
    pages.push({ kind: "models", path: `${r.base}/models`, title: "Models", text: ["# Models", ...models.map((m) => m.text)].join("\n\n") });
  }
  for (const m of models) pages.push({ kind: "model", path: `${r.base}/models/${m.name}`, title: m.name, text: `${m.text.replace(/^## /, "# ")}\n` });
  return pages;
}

function modelMarkdown(model: import("../reference/index.js").Model): string {
  const props = Object.entries(model.schema.properties ?? {}).map(
    ([name, prop]) => `- \`${name}\`${model.schema.required?.includes(name) ? " (required)" : ""}: ${mdType(prop)}${prop.description ? ` — ${firstSentence(prop.description)}` : ""}`,
  );
  return [`## ${model.name}`, model.description ?? "", props.length ? props.join("\n") : `Type: ${mdType(model.schema)}`]
    .filter(Boolean)
    .join("\n\n");
}

function operationMarkdown(r: ReferenceRoutes, op: Operation, { languages, compact }: MarkdownOptions): string {
  const { reference } = r;
  const out = [`# ${op.title}`, `\`${op.method.toUpperCase()} ${reference.servers[0]?.url ?? ""}${op.path}\``];
  if (op.description) out.push(op.description);
  const where: [string, string][] = [["path", "Path parameters"], ["query", "Query parameters"], ["header", "Headers"]];
  for (const [kind, title] of where) {
    const params = op.params.filter((p) => p.in === kind);
    if (params.length) {
      out.push(`## ${title}\n\n${params.map((p) => `- \`${p.name}\` (${mdType(p.schema)}${p.required ? ", required" : ""})${p.description ? `: ${oneLine(p.description)}` : ""}`).join("\n")}`);
    }
  }
  if (op.body) {
    const schema = op.body.schema.ref ? reference.models[op.body.schema.ref]?.schema : op.body.schema;
    const required = new Set(schema?.required ?? []);
    const props = Object.entries(schema?.properties ?? {});
    out.push(
      `## Body (\`${op.body.contentType}\`)${op.body.schema.ref ? `: ${op.body.schema.ref}` : ""}\n\n${props
        .map(([name, s]) => `- \`${name}\` (${mdType(s)}${required.has(name) ? ", required" : ""})${s.description ? `: ${oneLine(s.description)}` : ""}`)
        .join("\n")}`,
    );
  }
  const errors = compact ? op.responses.filter((x) => /^[45]/.test(x.status)) : [];
  for (const resp of op.responses.filter((x) => !errors.includes(x))) {
    const type = resp.schema ? `: ${mdType(resp.schema)}` : "";
    out.push(`## Response ${resp.status}${type}\n\n${resp.description ?? ""}${!compact && resp.example !== undefined && resp.status.startsWith("2") ? `\n\n\`\`\`json\n${JSON.stringify(resp.example, null, 2)}\n\`\`\`` : ""}`);
  }
  if (errors.length) out.push(`## Errors\n\n${errors.map((x) => `- ${x.status}${x.description ? `: ${oneLine(x.description.split(/\n\n|(?<=\.)\s/)[0]!)}` : ""}`).join("\n")}`);
  const samples = reference.languages
    .filter((l) => op.samples[l.id] && (!languages || languages.includes(l.id)))
    .map((l) => `### ${l.label}\n\n${op.sdk[l.id]?.signature ? `\`${op.sdk[l.id]!.signature!.replace(/\s*\n\s*/g, " ")}\`\n\n` : ""}\`\`\`${l.grammar}\n${op.samples[l.id]}\n\`\`\``);
  if (samples.length) out.push(`## Examples\n\n${samples.join("\n\n")}`);
  // Without model pages, the twin carries the types the operation names.
  if (!r.models && !compact) {
    const used = modelsUsed([...op.params.map((p) => p.schema), ...(op.body ? [op.body.schema] : []), ...op.responses.flatMap((x) => (x.schema ? [x.schema] : []))], reference.models);
    if (used.length) {
      out.push(`## Types\n\n${used.map((name) => modelMarkdown({ ...reference.models[name]!, schema: flatten(reference.models[name]!.schema, reference.models) })).join("\n\n")}`);
    }
  }
  return `${out.join("\n\n")}\n`;
}

/** The models `schemas` refer to, and the ones those refer to, in order of first use. */
function modelsUsed(schemas: import("../reference/index.js").Schema[], models: Record<string, import("../reference/index.js").Model>): string[] {
  const out: string[] = [];
  const visit = (s: import("../reference/index.js").Schema | boolean | undefined) => {
    if (!s || typeof s === "boolean") return;
    if (s.ref) {
      if (out.includes(s.ref) || !models[s.ref]) return;
      out.push(s.ref);
      visit(models[s.ref]!.schema);
      return;
    }
    for (const child of [s.items, s.additionalProperties, ...Object.values(s.properties ?? {}), ...(s.oneOf ?? []), ...(s.anyOf ?? []), ...(s.allOf ?? [])]) visit(child);
  };
  schemas.forEach(visit);
  return out;
}

function mdType(s: import("../reference/index.js").Schema): string {
  if (s.ref) return s.ref;
  if (s.type === "array" && s.items) return `array of ${mdType(s.items)}`;
  if (s.enum?.length) return `enum: ${s.enum.slice(0, 12).map((v) => String(v)).join(" | ")}${s.enum.length > 12 ? " | …" : ""}`;
  const variants = s.oneOf ?? s.anyOf;
  if (variants?.length) return variants.map(mdType).join(" | ");
  const t = Array.isArray(s.type) ? s.type.join(" | ") : (s.type ?? "any");
  return `${t}${s.format ? ` (${s.format})` : ""}${s.nullable ? ", nullable" : ""}`;
}

function oneLine(text: string): string {
  return text.replace(/\s*\n\s*/g, " ").trim();
}

/** A reference of the site, as the integration resolved it. */
export interface SiteReference extends RouteOptions {
  /** `""` for the main reference. */
  id: string;
  label: string;
  source: ReferenceSource;
  base: string;
  /** The banner of a legacy reference's pages, as HTML. */
  banner?: string;
}

export const siteRoutes = (r: SiteReference, format: UrlFormat) => loadRoutes(r.source, r.base, format, r);

/** The URL prefixes the references' pages live under: one injected route each. */
export function routeBases(references: SiteReference[]): string[] {
  return [...new Set(references.flatMap((r) => [r.base, ...(r.operationsBase ? [trimSlashes(r.operationsBase)] : [])]))];
}

/** The pages the route `/<base>/[...slug]` serves, of every reference: each page goes to the
 * longest prefix holding it, `api-reference/v1` before `api-reference`. */
export function routePaths(references: SiteReference[], format: UrlFormat, base: string) {
  const bases = routeBases(references).sort((a, b) => b.length - a.length);
  const owner = (path: string) => bases.find((b) => path === b || path.startsWith(`${b}/`));
  return references.flatMap((r) =>
    pages(siteRoutes(r, format))
      .filter((p) => owner(p.path) === base)
      .map((p) => ({ params: { slug: p.path.slice(base.length + 1) || undefined }, props: { route: p.route, ref: r.id } })),
  );
}

/** The prefix of a route pattern the integration injected: `/<base>/[...slug]`. */
export const routeBase = (pattern: string, references: SiteReference[]) =>
  routeBases(references)
    .sort((a, b) => b.length - a.length)
    .find((b) => pattern.endsWith(`/${b}/[...slug]`)) ?? "";

/** A guide as Markdown: its title, description and body, without the MDX imports. */
export function guideMarkdown(title: string, description: string | undefined, body: string): string {
  const text = body.replace(/^import\s.+?;?\s*$/gm, "").replace(/<div class="pd-frame-page" \/>\n*/g, "").trim();
  return `# ${title}\n\n${description ? `> ${description}\n\n` : ""}${text}\n`;
}
