import type { ConvertReport } from '@/engines/docx/client';

const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** "3 pages". */
export const describePages = (report: ConvertReport) => count(report.pages, 'page', 'pages');

/**
 * What the PDF shows differently from Word, one sentence per kind of
 * difference. Empty when the conversion is faithful.
 */
export function describeDifferences(report: ConvertReport): string[] {
  const notes: string[] = [];
  for (const { font, replacement } of report.substitutions) {
    notes.push(`${font} isn't available here, so ${replacement} is used. Line breaks may differ.`);
  }
  const left: string[] = [];
  if (report.pictures) left.push(count(report.pictures, 'picture', 'pictures'));
  if (report.equations) left.push(count(report.equations, 'equation', 'equations'));
  if (report.footnotes) left.push(count(report.footnotes, 'footnote', 'footnotes'));
  if (report.headers) left.push(count(report.headers, 'header or footer', 'headers or footers'));
  if (left.length) notes.push(`Not included yet: ${joinList(left)}.`);
  if (report.tables) {
    notes.push(
      `${count(report.tables, 'table is', 'tables are')} shown as plain text, cell by cell.`,
    );
  }
  if (report.numberFormats) {
    notes.push(
      `${count(report.numberFormats, 'list number uses', 'list numbers use')} a numbering style that isn't supported and ${report.numberFormats === 1 ? 'shows' : 'show'} as 1, 2, 3.`,
    );
  }
  if (report.missing) {
    notes.push(
      `${count(report.missing, 'character has', 'characters have')} no matching font and show as boxes.`,
    );
  }
  return notes;
}

function joinList(items: string[]): string {
  if (items.length < 2) return items.join('');
  return `${items.slice(0, -1).join(', ')} and ${items.at(-1)}`;
}
