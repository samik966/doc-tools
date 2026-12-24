# 0013. Input size limits and engine memory

- Status: accepted
- Date: 2026-12-23

## Context
Everything runs in the tab, so a file's size is bounded by the device's memory, not by a server. A tab that runs out of memory crashes and loses the user's work. Measured in Chromium on a 16 GB machine (peak tab memory, photo PDFs of the given size), most tools needed about 6.5 times the file, and Word to PDF about 11 times:

| Input | Merge | Rotate | Compress, lossless | Word to PDF |
|---|---|---|---|---|
| 250 MB | 1,721 MB | 1,615 MB | 1,868 MB | 2,834 MB |
| 500 MB | 3,548 MB | 3,072 MB | 3,515 MB | 5,576 MB |

Three causes, found by measuring engine memory in Node:
- **Output growth.** pdf-writer starts with an 8 KB buffer and doubles it, so writing a copy briefly holds the old and new buffers: up to three times the document.
- **Memory that stays.** WebAssembly memory never shrinks; a worker keeps its peak until it is ended, 60 seconds after its last call.
- **Two engines at once.** Word to PDF runs lossless compression on its result while the docx engine still holds the document.

PDF input can't be streamed in pieces: the cross-reference table is at the end and objects are read in any order.

## Decision
- **Pre-sized output.** Operations whose output is about their input's size size their buffer from it, plus 1/64 and 64 KB: merge, rotate, page numbers, watermark, protect, unlock, lossless compression (the file) and images to PDF (the images' bytes). Split, organize and lossy compression, whose output can be any share of the file, grow as before; split trims each part's spare capacity, since all parts are held until the last is done. Word to PDF's typesetter already sized its output from its pictures. A file packed in object streams, or one being encrypted, gives a larger output than the estimate, and its buffer grows from there.
- **Release after large jobs.** A worker whose wasm memory is over 128 MB after a call, successful or not, asks to be ended; the client ends it once no call is pending and starts a fresh one on the next call. The render worker doesn't ask while documents are open for thumbnails.
- **Limits.** 250 MB per tool on a computer, 100 MB on devices that report 4 GB of memory or less, and on touch devices whose browser reports no memory (Safari, Firefox). Merge and Images to PDF count all files together; Convert Images, which converts one image at a time, counts each image. Each file picker shows its limit; a larger choice is refused with its size and the limit. The home page checks before reading anything: a file too large on its own is offered no tool, and files too large together are offered only tools that take them one at a time.
- **Pixels.** A picture's file size says little about its decoded size (4 bytes a pixel), so tools that decode pictures also refuse one over 150 megapixels on a computer and 64 megapixels on a small device, read from the file's header (PNG, JPEG, GIF, WebP, BMP) before decoding. Other formats are left to the decoder.
- **Out of memory.** A typed array or wasm memory the browser can't provide reads "This device ran out of memory for this file". A trap in wasm is either an allocation that aborted or a panic on a damaged file, which can't be told apart, so its message names both: close other tabs and try again, or the file may be damaged.

## Result
Peak tab memory after the change, same files:

| Input | Merge | Rotate | Compress, lossless | Word to PDF |
|---|---|---|---|---|
| 100 MB | 545 MB | 656 MB | 760 MB | 691 MB |
| 250 MB | 1,237 MB | 1,116 MB | 1,612 MB | 1,542 MB |
| 500 MB | 2,566 MB | 2,028 MB | 3,052 MB | 3,048 MB |

At the 250 MB limit the busiest tool peaks at about 1.6 GB, which a computer with 8 GB has to spare beside the browser and other apps; 500 MB would need about 3 GB. Word to PDF no longer needs a lower limit of its own.

## Consequences
- A worker that released its memory loads its engine again, from the browser cache, on the next call.
- Lossless compression stays the heaviest operation (about 6.4 times the file) because it holds the parsed document, the copy and the deflated object streams together.
- The limits are by device class, not measured on each device; a phone with little free memory can still run out, and then gets the out-of-memory message.
