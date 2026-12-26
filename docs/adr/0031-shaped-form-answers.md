# 0031. Form answers in scripts that need shaping

- Status: accepted
- Date: 2026-12-26

## Context
Fill & Sign refused form answers in scripts that need shaping (Indic, Thai, Arabic, Hebrew and others; ADR 0021), though it places such text on pages. Text placed on a page is shaped as given, but the PDF engine lays out an answer itself (ADR 0024): it fits the size to the box, breaks multiline answers into lines and aligns them, and all of that needs widths. Shaped widths come from the shape engine, a separate WebAssembly module in its own worker, loaded only for these scripts.

## Decision
Filling such answers takes three engine calls, with the shape engine between them:

1. `fill_pieces` lists the texts whose widths the layout needs: each answer's paragraphs as laid out, their words alone and with the space after them (in the word's font, as a line shapes it), the clusters of words that may break, a single-line answer's comb cells, and a space; sorted, once each. It lists none when the answers need no shaping, and filling then goes on as before.
2. The shape engine shapes them; `fill_lines` lays the answers out with their widths and lists the lines drawn, in order.
   - A paragraph that fits is measured as shaped. Text that doesn't is broken between words, and a candidate line is measured as its words with their spaces.
   - A word too wide for the box breaks between clusters (a character with the marks and following vowels attached to it, and the characters a joiner ties to the next), as Latin text does. Closing punctuation and quotes, small kana, iteration marks and ellipses stay with the character before, and opening punctuation and quotes with the one after: the main rules of Chinese and Japanese line breaking (`clusters` lists the characters). Scripts written without spaces (Chinese, Japanese, Korean, Thai, Lao, Khmer, Myanmar) wrap this way. Words in Hebrew, Arabic and the scripts after it to Sinhala never break, as their letters join or reorder across a break: with automatic size the text shrinks, to 4 pt, until each such word fits; at a fixed size, one wider than the box runs past it and is clipped.
3. The shape engine shapes the lines; `fill_form_shaped` lays the answers out again with the same widths, so the lines match, and draws each line's glyphs as stamps do, aligned by its shaped width.

- Shaping whole lines last keeps runs of both directions in their order (the Unicode Bidirectional Algorithm runs per line in the shape engine).
- When any answer drawn needs shaping, every answer drawn is shaped, as for placed text: a stamp's lines share one set of fonts. A single-line answer, and each cell of a comb answer, is centred on the cap height of the font the answer's first glyph is drawn in.
- A comb field draws a character per cell, as viewers do, with its combining marks and vowel signs, and the consonant a Khmer coeng or Myanmar virama stacks under it, so they stay together; Chinese, Japanese and Korean answers keep their cells. An answer in Hebrew, Arabic or the scripts after it to Sinhala is drawn as one line, as its letters join.
- Alignment follows the field's `/Q`, as for other answers: a right-to-left answer in a left-aligned field starts at the left.
- Shaped lines or widths whose count doesn't match the answers are refused. Their text isn't compared: the page shapes exactly what the engine listed.

## Consequences
- Answers in every script the shape engine covers can be filled and locked; filling Latin, Greek and Cyrillic answers is unchanged, and the page asks the engine for pieces only when a new answer, or with locking a stored one, needs shaping.
- Such fills hand the file to the PDF worker three times. It is transferred there and back, never copied; the engine copies it in for each call and frees it after, so peak memory is that of a plain fill.
- Line breaks come from the sum of the words' or clusters' widths, which can differ slightly from the shaped line's (kerning, contextual forms across a cluster break): a line may end a little short of, or past, the box edge. Breaks in Thai and the other scripts without spaces fall between clusters, not between words, as no dictionary is bundled.
- The PDF engine budget rises from 256 000 to 261 000 bytes gzip (4.5 KB: two entry points, the layout pass, reading shaped widths, line and comb cell breaks) and the worker budget from 11 500 to 11 800.
