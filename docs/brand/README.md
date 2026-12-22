# Brand: tessari-chat logo

Master files: `logo.svg` (badge, primary), `logo-mark.svg` (monochrome mark), `logo-mark-light.svg` (white mark for dark surfaces, embedded in the app sidebar), `icon.icns` (macOS bundle icon), `png/` (16-512 exports), `previews/` (renders).

Final design (v9, approved 2026-12-22): square badge; cloud-circle outline; the letter T as the transformer of a left-to-right neural mesh — input dots (dim) -> hidden columns -> bright output, thin semi-transparent connections passing behind the T; small indigo neuron dots on the T itself.

- Construction: rounded square badge, indigo gradient `oklch(~0.55 0.15 265)` per design tokens; inside it a single continuous cloud-circle outline (one stroke, soft outward bumps along the circle edge); letter T drawn from rounded strokes inside the cloud; three synapse nodes = the "AI forms" (terminals of the T).
- Clear space: 1/4 of the mark size on all sides.
- Minimum size: 24 px (badge), 16 px (mark).
- On dark surfaces use the badge as-is; on light surfaces the badge as-is (contrast >= 4.6:1 on white).
- Do not: recolor, add shadows, place on clashing gradients, rotate.
