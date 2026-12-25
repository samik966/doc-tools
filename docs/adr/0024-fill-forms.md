# 0024. Filling and locking form fields

- Status: accepted
- Date: 2026-12-25

## Context
The Fill & Sign tool fills a PDF's interactive form (ISO 32000-1 §12.7). The web page needs the fields to show (names, kinds, values, options and where each widget sits), and a way to write new values that every viewer shows the same. A value alone isn't enough: viewers draw a field from its appearance stream, and only some rebuild appearances when `/NeedAppearances` asks them to. People also expect to "flatten" a filled form, so the answers can't be edited by accident.

## Options
1. **Set values and `/NeedAppearances`.** Least code, but the result depends on each viewer; many previewers and printers show empty fields.
2. **Set values and write new appearances.** The output looks the same everywhere, and stays an editable form.
3. **Draw the answers onto the pages with the stamp code, ignoring the form.** Works for locking, but leaves the form's old values in place when it isn't locked.

## Decision
Option 2, with locking on top: `form_fields` lists the fields, and `fill_form` sets values, writes appearances and, with `lock`, draws every widget's appearance into its page.
- **Fields.** Terminal fields are read from the form's field tree, with inherited `/FT`, `/Ff`, `/V`, `/DA`, `/Q`, `/MaxLen` and `/Opt` (§12.7.3.1). A widget's page comes from the pages' `/Annots`, not `/P`, which is optional. Names are fully qualified, joined by `.`, as text.
- **Text and choice fields.** `/V` is set, as PDFDocEncoding when ASCII and UTF-16BE otherwise, and a choice field's `/I` is removed. A choice field stores the export value of the option shown. Each widget gets a new form XObject as its normal appearance: background and border from `/MK /BG`, `/BC` and `/BS /W`, then the text clipped to the box, in the size and colour of `/DA` (size 0 fits the box, up to 12 pt), aligned by `/Q`, turned by `/MK /R`. Multiline fields wrap between words; comb fields put a character in each cell. Text is drawn in Helvetica when WinAnsi can encode it, and otherwise in the bundled Liberation Sans subset, as stamps are (ADR 0020), so the `/DA` font isn't needed. Text in scripts that need shaping is refused for now.
- **Check boxes and radio buttons.** `/V` and each widget's `/AS` are set to the on state, or `Off`; the existing appearances are kept.
- **Locking.** Each visible widget's normal appearance (the new one, or the existing one for the state shown) is drawn in a page overlay, placed by §12.5.5 algorithm 8.1. Widgets are left out of `/Annots` and the form is removed from the catalog. Other annotations stay.
- **XFA.** When not locked, `/XFA` is removed: viewers that support XFA would show its data instead of the fields just filled.
- **Importer.** Objects can be written with entries set or removed (`Importer::set_entries`), and left out (`Importer::leave_out`); the stamp module's fonts and text drawing are shared. Widgets and states are kept in vectors searched in order, as forms have few fields and each new hash map type costs the engine code.
- **Boundary.** Fields cross to JavaScript as JSON built by hand; values come back as one string of names and values separated by NUL characters. No serialisation crate is added.

## Consequences
- The PDF engine grows by about 13.5 KB gzip (213.0 to 226.5 KB, by `build-engine.sh`); its budget rises from 220,000 to 236,000 bytes. The PDF worker's glue passes 10 KB, and the worker budget rises to 11,000 bytes.
- Field values in scripts that need shaping (Indic, Arabic, Hebrew, Thai, CJK) are refused until the Fill & Sign page shapes them, as stamps do (ADRs 0021 and 0022).
- Signature fields and push buttons can't be filled. Form scripts (formatting, calculation) don't run, so a calculated total isn't updated, and a password field's value is stored but not drawn.
