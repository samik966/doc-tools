# 0016. Tool cards, group colours and numbered steps

- Status: accepted
- Date: 2026-12-24

## Context

The home page listed fifteen tools as rows of text under small grey group labels: one long list, with nothing to tell the groups or tools apart at a glance. Tool pages put the picker and the options side by side with no order given. DESIGN.md had ruled out cards, icon tiles, colour by group and numbered sections, as patterns that often carry no information.

Here they carry information: a group's colour and a tool's icon let a returning user find a tool without reading every row, and numbers give the order a first-time user takes through a tool page.

## Decision

- **Cards.** Each tool is a card on the desk (`--paper`, a 1 px rule, `--radius-lg`): its mark, its name, its one-line summary. One column on phones, two from 640 px, three from 1000 px. On hover the border takes the group's colour and the card lifts with `--shadow-paper`. The list after a pick uses the same cards.
- **Marks.** `components/ToolMark`: the tool's icon, 24 px strokes in `components/Icon`, on a 44 px tile (52 px on its page, a 32 px disc in a shortcut) tinted in the group's colour. Each manifest names its icon (`ToolIcon` in `features/types.ts`, so the contract imports nothing; the app checks it against `IconName` where it draws the mark).
- **Group colours.** Organize blue (the pen), Convert teal, Security amber, Optimize & edit violet, each a strong colour on a soft tile, in both schemes (`--group-*`, `--group-*-soft`). Icon on tile is at least 5.4:1, above AA for text; colour is never the only cue, since each group has a heading.
- **Tabs over the tools.** All, then one tab per group with its count and a dot in its colour. All is chosen on arrival, so no tool is hidden until asked: it shows the groups under their headings; a group's tab shows only its cards. WAI-ARIA tabs with automatic activation (arrow keys, Home, End). The row wraps on desktop and scrolls sideways on phones, where a chosen tab scrolls fully into view. The chosen tab is ink on the desk, the strongest contrast on the page, not a group colour, so it reads as chosen in every group.
- **Popular tools.** Under the home picker, shortcuts to Compress PDF, Merge PDF, PDF to Word and Word to PDF, the tools most visits are for. They fill the space beside the picture on desktop and save a scroll on phones.
- **Tool page.** The mark beside the title. Numbered steps, worded per tool (`ToolLayout`'s `steps`): what to give, over the input ("1 Choose a PDF"), and what to choose, over the panel ("2 Pick a compression level"), for tools that have anything to choose. The main button is the last step and needs no number.
- **One mapping from group to colour**, in `tokens.css`: `[data-group]` sets `--tone` and `--tone-soft` for a mark and for a card. A new group adds its tokens and one rule there. Every tool already opens with its recommended option chosen.
- **Dark scheme.** The home picture is dimmed further (`brightness(0.7)`), so the paper doesn't outshine the page.

## Consequences

- DESIGN.md's list of avoided patterns drops cards, icon tiles, colour by group and numbered sections.
- The sticky action bar on phones was checked on every tool page: scrolled to the end, it covers nothing.
- Initial CSS grows by about 0.5 KB; no new dependency.
