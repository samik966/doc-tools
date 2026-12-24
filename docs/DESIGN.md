# Design

The interface is a desk with paper on it. The user's document looks like an object: white, with a soft shadow. Tools are cards of paper on the desk, which lift under the pointer. Everything else (navigation, options, lists) is flat on the desk and separated by thin rules. One accent colour, the pen, marks what can be acted on.

Tokens live in `web/src/app/styles/tokens.css`. Components use them through CSS Modules and hard-code no colours, sizes or durations.

## Colour

| Token | Light | Dark | Use |
|---|---|---|---|
| `--desk` | `#ECEEEA` | `#141619` | page background |
| `--paper` | `#FFFFFF` | `#1E2125` | documents, file rows, results |
| `--ink` | `#191B1F` | `#E9EBEE` | text |
| `--muted` | `#5D636B` | `#9AA1AA` | secondary text, labels |
| `--rule`, `--rule-strong` | `#D6D9D3`, `#B9BDB6` | `#2E3238`, `#454A52` | separators, control borders |
| `--pen` | `#2741C9` | `#93A4FF` | primary actions, links, focus |
| `--ok` | `#1F7A4D` | `#6FD39C` | finished jobs |
| `--danger` | `#B42318` | `#FF8A80` | errors only |
| `--group-organize` | `#2741C9` | `#9CACFF` | Organize tools' marks |
| `--group-convert` | `#0B6B5F` | `#6FD6C6` | Convert tools' marks |
| `--group-security` | `#8A4F00` | `#F0B862` | Security tools' marks |
| `--group-optimize` | `#6A3BC0` | `#C4A8FF` | Optimize & edit tools' marks |

Each group colour has a `-soft` tint for the tile under the icon (ADR 0016).

- Text and controls meet WCAG 2.2 AA (4.5:1) on both `--desk` and `--paper`, in both schemes.
- Text on a `--pen` fill uses `--on-pen` (7.7:1), never `--muted`, which nearly matches the pen in dark.
- Text is never faded with `opacity`: a disabled or removed state turns it `--muted`, which stays above 4.5:1, and a disabled primary button loses its fill. Only pictures and items being dragged fade.
- The scheme follows the system (`color-scheme: light dark`, `light-dark()`); there is no toggle.
- Red is never an action colour: it only means something went wrong.

## Type

One family, Atkinson Hyperlegible Next, variable weight 200–800 (ADR 0008). It was designed for low-vision readers and keeps similar glyphs (`Il1`, `0O`, `rn`/`m`) apart, which matters in file names and page ranges.

| Token | Size | Use |
|---|---|---|
| `--text-xs` | 13 px | page numbers, captions |
| `--text-sm` | 14 px | hints, section labels, footer |
| `--text-base` | 16 px | body |
| `--text-md` | 17 px | inputs (no iOS zoom on focus), primary buttons, list titles |
| `--text-lg` | 20 px | drop-zone label |
| `--text-2xl` | 30 → 44 px (fluid) | page title |

- Headings use `text-wrap: balance`, paragraphs `text-wrap: pretty`.
- Numbers that change in place (sizes, durations, page counts) use `tabular-nums`.
- No italics, no all-caps labels, no second display face.

## Layout

Mobile first: the base styles are the phone layout, and wider screens add to them.

- **Phone.** One column: picker, files, options. The action bar (status, then the main button, or the result once done, with Download and, where the device can share files, Share) stays at the bottom of the screen. Tap targets are at least 48 px (`--tap`). On touch screens the file picker is a large button; the drop zone appears only where a fine pointer can drag files (`(hover: hover) and (pointer: fine)`).
- **Desktop, from 900 px.** Its own composition, not a stretched phone. Tool pages have two columns: the document on the left, a flat options panel on the right, set off by a rule and sticky while the page scrolls; the action bar ends the panel. The whole window takes dropped files, with an outline while files are over it. The tool list becomes two columns.
- Content is at most 1120 px wide (`--content`). Spacing uses 4 px steps (`--space-*`).
- Radii: 3 px for page sheets, 10 px for controls and marks, 14 px for primary actions and cards.
- **Home.** The picker comes first, under a one-line headline, with shortcuts to the popular tools under it. As on tool pages, the whole window takes dropped files. Tools are cards under tabs (All, then one per group): one column on phones, two from 640 px, three from 1000 px. After a pick, the page lists only the tools that take those files, as the same cards.
- **Tool pages.** The tool's mark beside its title, then numbered steps worded for the tool: what to give, over the input, and what to choose, over the panel, where there is anything. The main button ends the panel.

## Imagery

One photograph: a sheet of paper on the desk, cut out so the desk shows through, desktop only (phones download nothing for it). It is decoration, so its `alt` is empty, and it is dimmed in the dark scheme. The same picture, with the name set in the interface font, is the link preview (`public/og.jpg`). The source picture was generated with Google Gemini, then cut out and cleaned up here; it shows no real product or person. No other illustrations, icons for decoration or stock imagery.

Icons (`components/Icon`) are 24 px strokes drawn for this app: direction and actions (move, turn, remove, back), always inside a labelled control, and one per tool. A tool's icon appears only in its mark (`components/ToolMark`), on a tile in its group's colour, beside the tool's name.

## Motion

Motion explains a change; it never decorates.

- Pressing a button scales it to 0.97 over 140 ms, so a tap is felt before the work starts.
- Ease-out `cubic-bezier(0.23, 1, 0.32, 1)` for anything entering or responding; never ease-in for UI.
- Durations: 140 ms (press), 180 ms (colour and state), 240 ms (layout). Nothing over 300 ms.
- Only `transform` and `opacity` are animated.
- Hover styles apply only under `@media (hover: hover)`, so they don't stick on touch.
- Reordering with the buttons and changing page run as view transitions: a reorder moves only the two swapped items; a page change crossfades.
- Long jobs that work item by item (pages to images, image conversion, images to PDF) show real progress, "3 of 12" with a bar; single-step jobs show a spinner.
- `prefers-reduced-motion: reduce` sets every duration to zero and skips view transitions.

## Avoided

These patterns are common in generated interfaces and carry no information here:
- arrows on buttons and cards (arrows only for direction: back, move earlier or later);
- middle dots as separators, eyebrow labels and pills above headings;
- cards around content that isn't a choice, coloured left borders;
- glows, gradients, dithering, sparkle icons, pulsing status dots;
- sections that fade in on scroll;
- marketing copy, invented numbers, and words like "quiet", "real" and "seamless".

Status is said in words ("Done in 55 ms"), with colour as support.
