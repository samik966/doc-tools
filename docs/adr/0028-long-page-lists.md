# 0028. Long page lists render only the pages near view

- Status: accepted
- Date: 2026-12-26

## Context
The page organizer and Fill & Sign rendered every page of a document at once: a card with a thumbnail, a label and five buttons, or a sheet with its form boxes and marks. On a 5100-page PDF, opening the organizer froze the page for 1.3 s and every edit for 200–370 ms, nearly all of it the browser's layout, pre-paint and paint of 5100 cards; Fill & Sign froze for 251 ms. Thumbnails were already drawn only near the viewport, so pixels weren't the cost; elements were.

`content-visibility: auto` on the cards, which skips layout and paint off screen, made edits slower (600–900 ms): every card still holds two intersection observers, which keep the skipped cards' sizes in play.

## Decision
- **`hooks/useNearRows`.** Given each row's bottom from the list's top, it returns the rows within a margin of the viewport (a binary search: no cost per page). It keeps only the list's position in the viewport, followed on scroll and resize a frame at a time and measured again after each render, and works out the rows during render, so they never lag a new layout; scrolling renders again only when the rows change. Only those rows are rendered; each item is placed at its own position, so the list keeps its full height and the scroll bar its meaning.
- **Page organizer.** `useGrid` fits as many columns of at least 160 px as the grid's width allows, as its CSS did with `auto-fill`, and measures a card's height; each card is placed at its row's and column's offset. Grid rows aren't used for this: a column count read from the browser includes columns the placed cards create, and browsers cap the number of grid lines (10,000 in Firefox) below the pages a phone's single column can need. Labels stay on one line, so every card has the measured height. Cards carry `aria-setsize` and `aria-posinset`, so assistive technology knows the list's length. The margin is 1200 px, beyond the 400 px at which thumbnails load.
- **Fill & Sign.** Page heights follow from their sizes and the column's width (`useColumn`); each sheet is placed at its offset. Pages with form fields or marks stay rendered wherever they are, so Tab reaches every field and a mark's page keeps its state. The margin is 1600 px, beyond the 600 px at which pages load.
- In both, the item holding keyboard focus (`hooks/useFocusedItem`) stays rendered, and in the organizer the card being dragged, so scrolling or dragging far doesn't drop focus or end the drag.

## Consequences
- On the 5100-page PDF: the organizer's longest freeze 1296 ms → 6 ms and peak tab memory 658 → 239 MB, edits under the 50 ms long-task mark; Fill & Sign's freeze 251 ms → 14 ms, memory 390 → 250 MB.
- The browser's find-in-page sees only the pages near view; a screen reader's reading cursor stops at the last rendered page, with its position in the list given by `aria-posinset`.
- Cards in the organizer have one height (their thumbnail is fitted to a fixed frame); a layout with cards of varied heights would need each row measured.
