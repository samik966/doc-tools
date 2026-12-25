# 0023. Bookmarks and form fields in Merge and Split

- Status: accepted
- Date: 2026-12-25

## Context
Merge and Split copied pages with what they reference, so links and form widgets came along, but not the document-level entries that hold them together. Bookmarks and the form's field list were lost, and so was the name tree, which broke links and bookmarks that go to a named destination. Single-document operations (rotate, organize, stamp, compress) copy the whole catalog (`Importer::catalog`), which works only for one source whose pages all keep their objects.

## Options
1. **Copy the catalog entries as they are.** In a part, every bookmark and field of the document stays, most leading nowhere. In a merge, only one document's catalog can win.
2. **Rebuild them from the pages written.** Bookmarks and fields follow their pages, and several sources combine.

## Decision
Option 2, with `Importer::bookmarks_and_forms`, called by Merge for each file and by Split for each part.
- **Bookmarks.** A bookmark is kept when it leads to a page written, or to no page in the document (a web link), or when one below it is kept; then it stays as a heading, without its destination if that page was left out. Each source's bookmarks follow the previous source's, at the top level. Title, colour, style and open state are kept, and `/Count` is recomputed.
- **Named destinations.** Bookmarks, link annotations and go-to actions that name a destination get the explicit destination it names: a name from the catalog's `/Dests`, a string from the `/Dests` name tree, each falling back to the other (§12.3.2.3), so the output needs no name tree, and names that two merged documents share can't clash. A name may be an object of its own. A name the document doesn't define is copied as it is.
- **Form fields.** A field is kept when one of its widgets is in the `/Annots` of a page written. Fields and widgets that aren't kept are left out of the copy and of the `/Kids` arrays that list them; a button field's `/Opt`, which matches its `/Kids` by position, keeps the entries of the widgets kept; a part with no field takes nothing of the form, its default resources included, but the fonts that the default appearances of free text notes on its pages name. `/XFA` and `/SigFlags` aren't carried: an XFA form describes the whole original document, and merging or splitting invalidates signatures.
- **Names across files.** Fields of one fully qualified name share a value. In a merge, a top-level field whose name an earlier file took gets a number (`name_2`, `name_3`), compared as text (PDFDocEncoding, UTF-16BE or UTF-8) and added in the name's own encoding (UTF-16 names get a UTF-16 suffix); fields that share a name within one file keep sharing it. Below a top-level field with no name, its named fields are the ones numbered.
- **Form actions.** Reset, submit and hide actions list fields by reference or by name. A field left out becomes an empty name, which matches no field, so an include list doesn't turn empty, which means every field. A name that no kept field of its document defines becomes an empty name too, so it can't meet another document's field. A name whose top-level part was renamed follows it, numbered in its own encoding; other names keep their bytes. Lists, names and `/DA` strings that are objects of their own, and `/Kids`, are treated alike. Operations on one document leave these lists as they are.
- **Appearance defaults.** Default resources (`/DR`) are combined. A name an earlier file gave another object is renamed (`/Helv` → `/Helv_2`), and, for a font, so is every use of it in that file's default appearance strings (compared with `#xx` escapes read, and written escaped) (`/DA`, in fields and free text annotations). `/DA` comes from the first file with one; a later file's own form-level `/DA` and `/Q`, when they differ from the output's, are written onto its top-level fields that don't set them. `/NeedAppearances` is set if any file sets it.
- **Collections.** Named destinations are read once per file into a sorted vector and looked up by binary search: documents made with LaTeX's hyperref define tens of thousands. Edited fields are marked in a hash set of object ids, the type the importer already uses, as every copied object is checked against it. Field names and default resources are kept in plain vectors searched in order, as they are only checked against each other: new hash map and B-tree types each cost the engine several KB of code.

## Consequences
- The PDF engine grows by about 18.7 KB gzip (198.7 to 217.4 KB, by `build-engine.sh`), most of it the form code; its budget rises from 201,000 to 220,000 bytes (the size check compresses less tightly than `gzip -9`).
- External links to a named place in the output (`file.pdf#name`) no longer resolve, as the output has no name tree.
- Form scripts (JavaScript in calculate, format and validate actions, `getField`) refer to fields by name, and aren't rewritten: in a merged file's later copy, a renamed field's script still names the earlier copy's fields.
- Widgets that are missing from their page's `/Annots` drop their field. Page labels, structure tags, layers, attachments and threads still aren't carried across documents.
