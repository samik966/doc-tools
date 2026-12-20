# 0008. Self-host one variable typeface

- Status: accepted
- Date: 2026-12-19

## Context
The interface used the system font stack. System fonts differ by platform in width and glyph shapes, so layouts measured on one device wrap differently on another, and several of them make `I`, `l` and `1` hard to tell apart in file names and page ranges. A web font costs bytes on the first visit and can shift text when it arrives.

## Options
Latin subset, variable weight axis, woff2.

| | Size | Notes |
|---|---:|---|
| System stack | 0 | Different metrics per platform; ambiguous glyphs in some |
| Public Sans | 26.8 KB | Neutral; `Il1` close |
| Atkinson Hyperlegible Next | 34.0 KB | Built for legibility; distinct `Il1`, `0O` |
| Hanken Grotesk | 34.7 KB | Narrow counters at small sizes |
| Schibsted Grotesk | 46.8 KB | Largest |

## Decision
Atkinson Hyperlegible Next, normal style, weights 200–800, self-hosted from `web/src/app/styles/fonts/` (copied from `@fontsource-variable/atkinson-hyperlegible-next` 5.3.1; no npm dependency). SIL Open Font License 1.1.

- Two files split by `unicode-range`: latin (34.0 KB), always used, and latin-ext (19.1 KB), fetched only when a page shows such characters.
- `font-display: swap` with a fallback face: local Arial or Liberation Sans with `size-adjust: 99.3%`, `ascent-override: 99.1%`, `descent-override: 31.8%`, `line-gap-override: 0%`, computed from both fonts' metrics. Text keeps its line breaks and height when the web font replaces it.
- No preload: the fallback already matches, so the font is off the critical path.
- No italic file; the interface doesn't use italics.

## Consequences
- First visit downloads about 34 KB more; later visits use the HTTP cache. The size check counts woff2 files at their served size against a 36 000-byte budget each.
- One family covers every weight through the variable axis, so no extra files when a weight is added.
- The licence is in `fonts/OFL.txt` and in `web/public/third-party-notices.txt`.
