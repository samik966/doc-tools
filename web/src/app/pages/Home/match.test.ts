import { describe, expect, it } from 'vitest';
import type { ToolManifest } from '@/features/registry';
import { hasUnsupported, kindOf, matchTools } from './match';

const tool = (id: string, accepts: ToolManifest['accepts']): ToolManifest => ({
  id,
  title: id,
  summary: '',
  icon: 'merge',
  category: 'organize',
  accepts,
  load: async () => ({ default: () => null }),
});
const tools = [
  tool('merge', { kind: 'pdf', multiple: true }),
  tool('split', { kind: 'pdf', multiple: false }),
  tool('unlock', { kind: 'pdf', multiple: false, locked: true }),
  tool('convert', { kind: 'image', multiple: true, oneAtATime: true }),
  tool('to-pdf', { kind: 'image', multiple: true }),
];
const pdf = new File([''], 'a.PDF');
const png = new File([''], 'b.png', { type: 'image/png' });
const docx = new File([''], 'report.DOCX');
const ids = (list: ToolManifest[]) => list.map((t) => t.id);

describe('kindOf', () => {
  it('names the shared kind', () => {
    expect(kindOf([pdf, pdf])).toBe('pdf');
    expect(kindOf([png])).toBe('image');
    expect(kindOf([docx])).toBe('docx');
  });
  it('rejects mixes, unknown types and nothing', () => {
    expect(kindOf([pdf, png])).toBeUndefined();
    expect(kindOf([new File([''], 'notes.txt')])).toBeUndefined();
    expect(kindOf([])).toBeUndefined();
  });
});

describe('hasUnsupported', () => {
  it('flags files that are not PDFs, images or Word documents', () => {
    expect(hasUnsupported([pdf, png, docx])).toBe(false);
    expect(hasUnsupported([pdf, new File([''], 'report.doc')])).toBe(true);
  });
});

describe('matchTools', () => {
  it('offers single-file tools only for one file', () => {
    expect(ids(matchTools(tools, 'pdf', 1))).toEqual(['merge', 'split', 'unlock']);
    expect(ids(matchTools(tools, 'pdf', 3))).toEqual(['merge']);
    expect(ids(matchTools(tools, 'image', 2))).toEqual(['convert', 'to-pdf']);
  });

  it('offers only one-at-a-time tools for files too large together', () => {
    expect(ids(matchTools(tools, 'pdf', 3, undefined, true))).toEqual([]);
    expect(ids(matchTools(tools, 'image', 2, undefined, true))).toEqual(['convert']);
  });
  it('offers only Unlock for a password and lists it first for limits', () => {
    expect(ids(matchTools(tools, 'pdf', 1, 'password'))).toEqual(['unlock']);
    expect(ids(matchTools(tools, 'pdf', 1, 'restricted'))).toEqual(['unlock', 'merge', 'split']);
  });
});
