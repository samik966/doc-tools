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
  if (report.pictures) {
    notes.push(
      `${count(report.pictures, 'picture is', 'pictures are')} left out: charts, shapes and some image formats (EMF, WMF) aren't supported.`,
    );
  }
  if (report.equations) {
    notes.push(`Not included yet: ${count(report.equations, 'equation', 'equations')}.`);
  }
  if (report.footnotes) {
    notes.push(
      `${count(report.footnotes, 'note is', 'notes are')} left out: the file doesn't hold ${report.footnotes === 1 ? 'its' : 'their'} text.`,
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
