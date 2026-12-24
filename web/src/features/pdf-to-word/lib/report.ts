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
        ? 'This PDF is scanned: its pages come across as pictures, with no text to edit.'
        : `${count(report.scanned, 'page is', 'pages are')} scanned and kept as ${report.scanned === 1 ? 'a picture' : 'pictures'}, with no text to edit.`,
    );
  }
  if (report.turned) {
    notes.push(
      `${count(report.turned, 'character is', 'characters are')} set at an angle and left out.`,
    );
  }
  if (report.skewed) {
    notes.push(
      `${count(report.skewed, 'picture is', 'pictures are')} set at an angle and left out.`,
    );
  }
  if (report.unreadable) {
    notes.push(
      `${count(report.unreadable, 'picture is', 'pictures are')} in a form this tool can't read, and left out.`,
    );
  }
  if (report.overBudget) {
    notes.push(
      `${count(report.overBudget, 'picture is', 'pictures are')} left out to stay within memory, once the pictures kept reached the limit for one conversion. Splitting the PDF and converting the parts keeps more of them.`,
    );
  }
  if (report.unknown) {
    notes.push(
      `${count(report.unknown, 'character', 'characters')} couldn't be read: the PDF's fonts don't say what they are.`,
    );
  }
  return notes;
}
