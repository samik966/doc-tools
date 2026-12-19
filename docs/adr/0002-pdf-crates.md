# 0002. hayro-syntax (read) + pdf-writer (write) for PDF structure work

- Status: accepted
- Date: 2026-12-19

## Context
Merge, split, organize, rotate, stamp, unlock and compress all need to read and write PDF structure. They don't need rendering.

## Options (measured, wasm32, opt-level z + LTO, gzip -9)
| Option | Size | Notes |
|---|---:|---|
| lopdf 0.48 | 330 KB | Read and write in one crate; needs getrandom + JS glue on wasm |
| hayro-syntax 0.10 + pdf-writer 0.16 | 106 KB | Read-only parser with xref repair and full Standard Security Handler decryption; spec-exact streaming writer |
| pdf 0.10 | — | Low maintenance activity |
| Own parser | — | Months to match repair and crypto coverage |

## Decision
hayro-syntax + pdf-writer. We write a small "object copier" that walks hayro objects and re-emits them through pdf-writer with renumbered references. Every operation builds on that copier.

## Consequences
- We own the copier (~a few hundred lines), so it needs thorough tests against fixtures, plus `qpdf --check` on all output.
- Encryption on *write* (Protect tool, M3) isn't covered by either crate; evaluated separately in M3.
