/** Turns ```mermaid fences into `<pre class="pd-mermaid">` holding the diagram's source, before
 * the code highlighter sees them; `astro/mermaid.ts` draws them in the browser. */

type Code = { type: string; lang?: string | null; value: string };

const diagram = (node: Code) => ({
  type: "paragraph",
  data: { hName: "pre", hProperties: { className: ["pd-mermaid"] } },
  children: [{ type: "text", value: node.value }],
});

export function satteriMermaid() {
  return {
    name: "perseid-docs-mermaid",
    code(node: Code, ctx: { replaceNode(node: unknown, next: unknown): void }) {
      if (node.lang === "mermaid") ctx.replaceNode(node, diagram(node));
    },
  };
}

type Tree = { type: string; lang?: string | null; value?: string; children?: Tree[] };

export function remarkMermaid() {
  const visit = (node: Tree) => {
    node.children?.forEach((child, i) => {
      if (child.type === "code" && child.lang === "mermaid") node.children![i] = diagram(child as Code);
      else visit(child);
    });
  };
  return visit;
}

type Processor = { options?: { mdastPlugins?: unknown[]; remarkPlugins?: unknown[] } };

export function registerMermaid(processor: Processor | undefined): boolean {
  if (Array.isArray(processor?.options?.mdastPlugins)) processor.options.mdastPlugins.push(satteriMermaid());
  else if (Array.isArray(processor?.options?.remarkPlugins)) processor.options.remarkPlugins.push(remarkMermaid);
  else return false;
  return true;
}
