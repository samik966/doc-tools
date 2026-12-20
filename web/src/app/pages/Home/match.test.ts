import { describe, expect, it } from 'vitest';
import type { ToolManifest } from '@/features/registry';
import { hasUnsupported, kindOf, matchTools } from './match';

const tool = (id: string, accepts: ToolManifest['accepts']): ToolManifest => ({
  id,
  title: id,
  summary: '',
  category: 'organize',
  accepts,
  load: async () => ({ default: () => null }),
});
const tools = [
  tool('merge', { kind: 'pdf', multiple: true }),
  tool('split', { kind: 'pdf', multiple: false }),
  tool('unlock', { kind: 'pdf', multiple: false, locked: true }),
  tool('convert', { kind: 'image', multiple: true }),
];
const pdf = new File([''], 'a.PDF');
const png = new File([''], 'b.png', { type: 'image/png' });
const ids = (list: ToolManifest[]) => list.map((t) => t.id);

describe('kindOf', () => {
  it('names the shared kind', () => {
    expect(kindOf([pdf, pdf])).toBe('pdf');
    expect(kindOf([png])).toBe('image');
  });
  it('rejects mixes, unknown types and nothing', () => {
    expect(kindOf([pdf, png])).toBeUndefined();
    expect(kindOf([new File([''], 'notes.txt')])).toBeUndefined();
    expect(kindOf([])).toBeUndefined();
  });
});

describe('hasUnsupported', () => {
  it('flags files that are neither PDFs nor images', () => {
    expect(hasUnsupported([pdf, png])).toBe(false);
    expect(hasUnsupported([pdf, new File([''], 'report.docx')])).toBe(true);
  });
});

describe('matchTools', () => {
  it('offers single-file tools only for one file', () => {
    expect(ids(matchTools(tools, 'pdf', 1))).toEqual(['merge', 'split', 'unlock']);
    expect(ids(matchTools(tools, 'pdf', 3))).toEqual(['merge']);
    expect(ids(matchTools(tools, 'image', 2))).toEqual(['convert']);
  });
  it('offers only Unlock for a password and lists it first for limits', () => {
    expect(ids(matchTools(tools, 'pdf', 1, 'password'))).toEqual(['unlock']);
    expect(ids(matchTools(tools, 'pdf', 1, 'restricted'))).toEqual(['unlock', 'merge', 'split']);
  });
});
