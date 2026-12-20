// Run with Bun on the SVG exported from flow.architecture.json by Archify.
const [input] = Bun.argv.slice(2);
if (!input) throw new Error("Usage: bun docs/assets/export-flow.ts <archify-export.svg>");

const svg = await Bun.file(input).text();
const bounds = "<!-- Boundaries (behind everything) -->";
const legend = svg.indexOf("<!-- Legend -->");
const description = /(<desc id="archify-diagram-description">)[^<]+(<\/desc>)/;
if (
    !svg.startsWith('<svg viewBox="0 0 720 410"') ||
    svg.split(bounds).length !== 2 ||
    legend < 0 ||
    !description.test(svg)
) {
    throw new Error("Expected the 720 × 410 canonical export of the flow diagram");
}

const lanes = [
    { y: 20, height: 100, captionY: 38, label: "01 / Rust source" },
    { y: 155, height: 113, captionY: 169, label: "02 / Copies in the executable" },
    { y: 303, height: 88, captionY: 317, label: "03 / Group in mono-watch" },
];
const frames = lanes.map(({ y, height, captionY, label }) =>
    `<rect x="40" y="${y}" width="640" height="${height}" rx="10" class="c-lane" stroke-width="1"/>\n` +
    `<text x="54" y="${captionY}" class="t-muted" font-size="10" font-weight="600">${label}</text>`
).join("\n");

const figure = svg.slice(0, legend).trimEnd()
    .replace(bounds, `${bounds}\n${frames}`)
    .replace(description, "$1One generic describe function produces copies for u8, u32, f64, &amp;str and (u8, char). mono-watch groups the five copies as app::describe for 2,029 bytes total.$2")
    + "\n</svg>\n";

for (const theme of ["light", "dark"]) {
    const output = new URL(`flow-${theme}.svg`, import.meta.url);
    await Bun.write(output, figure.replace("<svg ", `<svg data-theme="${theme}" `));
}
