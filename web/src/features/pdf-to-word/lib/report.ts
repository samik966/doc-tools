import type { ConvertReport } from '@/engines/pdf-docx/client';

const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** "3 pages". */
export const describePages = (report: ConvertReport) => count(report.pages, 'page', 'pages');

/** What the document lacks, one sentence per kind. Empty when nothing is. */
export function describeDifferences(report: ConvertReport): string[] {
  const notes: string[] = [];
  if (report.scanned) {
    notes.push(
      report.scanned === report.pages
        ? 'This PDF is scanned: its pages are pictures without text, so the document is empty.'
        : `${count(report.scanned, 'page is', 'pages are')} scanned, pictures without text, and left out.`,
    );
  }
  if (report.turned) {
    notes.push(
      `${count(report.turned, 'character is', 'characters are')} set at an angle and left out.`,
    );
  }
  if (report.unknown) {
    notes.push(
      `${count(report.unknown, 'character', 'characters')} couldn't be read: the PDF's fonts don't say what they are.`,
    );
  }
  return notes;
}
