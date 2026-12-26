# 0031. Form answers in scripts that need shaping

- Status: accepted
- Date: 2026-12-26

## Context
Fill & Sign refused form answers in scripts that need shaping (Indic, Thai, Arabic, Hebrew and others; ADR 0021), though it places such text on pages. Text placed on a page is shaped as given, but the PDF engine lays out an answer itself (ADR 0024): it fits the size to the box, breaks multiline answers into lines and aligns them, and all of that needs widths. Shaped widths come from the shape engine, a separate WebAssembly module in its own worker, loaded only for these scripts.

## Decision
Filling such answers takes three engine calls, with the shape engine between them:

1. `fill_pieces` lists the texts whose widths the layout needs: each answer's paragraphs as laid out, their words, and a space; sorted, once each. It lists none when the answers need no shaping, and filling then goes on as before.
2. The shape engine shapes them; `fill_lines` lays the answers out with their widths and lists the lines drawn, in order.
   - A paragraph that fits is measured as shaped. Text that doesn't is broken between words, and a candidate line is measured as its words plus spaces.
   - A word is never broken: its glyphs may join or reorder, so a word wider than the box runs past it and is clipped.
3. The shape engine shapes the lines; `fill_form_shaped` lays the answers out again with the same widths, so the lines match, and draws each line's glyphs as stamps do, aligned by its shaped width.

- Shaping whole lines last keeps runs of both directions in their order (the Unicode Bidirectional Algorithm runs per line in the shape engine).
- When any answer drawn needs shaping, every answer drawn is shaped, as for placed text: a stamp's lines share one set of fonts.
- A comb field's shaped answer is drawn as one line, not a character per cell, as its characters join.
- Alignment follows the field's `/Q`, as for other answers: a right-to-left answer in a left-aligned field starts at the left.
- Lines or widths that don't match the answers are refused, so a stale shaping can't draw the wrong text.

## Consequences
- Answers in every script the shape engine covers can be filled and locked; filling Latin, Greek and Cyrillic answers is unchanged, and the page asks the engine for pieces only when locking or when an answer needs shaping.
- Such fills parse the document three times: forms are usually small, and each parse is a fraction of the fill.
- Line breaks between words come from the sum of the words' widths, which can differ slightly from the shaped line's (kerning across spaces): a line may end a little short of, or past, the box edge.
- The PDF engine budget rises from 256 000 to 259 000 bytes gzip (3 KB: two entry points, the layout pass, reading shaped widths) and the worker budget from 11 500 to 11 800.
