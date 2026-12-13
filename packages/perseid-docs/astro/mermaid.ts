// Draws the page's `pre.pd-mermaid` diagrams with the site's colours, again when the theme changes.
const blocks = [...document.querySelectorAll<HTMLElement>("pre.pd-mermaid")];

async function draw() {
  const { default: mermaid } = await import("mermaid");
  const css = getComputedStyle(document.documentElement);
  const v = (name: string) => css.getPropertyValue(name).trim();
  mermaid.initialize({
    startOnLoad: false,
    theme: "base",
    fontFamily: v("--sl-font") || "inherit",
    themeVariables: {
      darkMode: document.documentElement.dataset.theme === "dark",
      background: "transparent",
      primaryColor: v("--pd-panel"),
      primaryTextColor: v("--pd-text"),
      primaryBorderColor: v("--pd-text-3"),
      secondaryColor: v("--pd-page"),
      tertiaryColor: v("--pd-page"),
      lineColor: v("--pd-text-3"),
      textColor: v("--pd-text-2"),
      clusterBkg: v("--pd-page"),
      clusterBorder: v("--pd-text-3"),
      fontSize: "14px",
    },
  });
  for (const block of blocks) {
    block.dataset.source ??= block.textContent ?? "";
    block.removeAttribute("data-processed");
    block.textContent = block.dataset.source;
  }
  await mermaid.run({ nodes: blocks });
}

if (blocks.length) {
  void draw();
  new MutationObserver(() => void draw()).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
}
