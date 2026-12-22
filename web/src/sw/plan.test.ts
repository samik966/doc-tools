import { describe, expect, it } from 'vitest';
import { type Build, plan, stem } from './plan';

const build: Build = {
  version: '2',
  shell: ['', 'manifest.webmanifest', 'assets/index-AAAAAAAA.js', 'assets/Tool-BBBBBBBB.js'],
  assets: [
    'assets/index-AAAAAAAA.js',
    'assets/Tool-BBBBBBBB.js',
    'assets/pdf_bg-CCCC-CCC.wasm',
    'assets/render_bg-DDDDDDDD.wasm',
  ],
};

describe('stem', () => {
  it('drops the content hash, hyphens included', () => {
    expect(stem('assets/pdf-docx_bg-CJZB_NmW.wasm')).toBe('assets/pdf-docx_bg.wasm');
    expect(stem('assets/index-dAevTj-l.js')).toBe('assets/index.js');
    expect(stem('manifest.webmanifest')).toBe('manifest.webmanifest');
  });
});

describe('plan', () => {
  it('fetches the shell on the first install', () => {
    expect(plan(build, [])).toEqual({ copy: [], fetch: build.shell, refresh: [] });
  });

  it('copies unchanged files and refreshes changed ones used before', () => {
    const p = plan(build, [
      '',
      'assets/index-AAAAAAAA.js',
      'assets/index-OLDOLDOL.css',
      'assets/pdf_bg-OLDOLDOL.wasm',
      'assets/render_bg-DDDDDDDD.wasm',
    ]);
    expect(p.copy).toEqual(['assets/index-AAAAAAAA.js', 'assets/render_bg-DDDDDDDD.wasm']);
    // The page and manifest keep their names across releases: always fetched.
    expect(p.fetch).toEqual(['', 'manifest.webmanifest', 'assets/Tool-BBBBBBBB.js']);
    expect(p.refresh).toEqual(['assets/pdf_bg-CCCC-CCC.wasm']);
  });

  it('leaves files never used to be fetched on demand', () => {
    expect(plan(build, ['assets/index-OLDOLDOL.js']).refresh).toEqual([]);
  });
});
