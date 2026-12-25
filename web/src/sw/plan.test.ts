import { describe, expect, it } from 'vitest';
import { type Build, plan, retire, stem } from './plan';

const build: Build = {
  version: '2',
  page: '',
  shell: ['', 'manifest.webmanifest', 'assets/index-AAAAAAAA.js', 'assets/Tool-BBBBBBBB.js'],
  assets: [
    'assets/index-AAAAAAAA.js',
    'assets/Tool-BBBBBBBB.js',
    'assets/pdf_bg-CCCC-CCC.wasm',
    'assets/render_bg-DDDDDDDD.wasm',
  ],
  cjk: 'assets/cjk-NEWNEWNE/',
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
    expect(plan(build, [])).toEqual({ fetch: build.shell, refresh: [] });
  });

  it('keeps stored files and refreshes changed ones used before', () => {
    const p = plan(build, [
      'assets/index-AAAAAAAA.js',
      'assets/index-OLDOLDOL.css',
      'assets/pdf_bg-OLDOLDOL.wasm',
      'assets/render_bg-DDDDDDDD.wasm',
    ]);
    // The page and manifest keep their names across releases: always fetched.
    expect(p.fetch).toEqual(['', 'manifest.webmanifest', 'assets/Tool-BBBBBBBB.js']);
    expect(p.refresh).toEqual(['assets/pdf_bg-CCCC-CCC.wasm']);
  });

  it('keeps stored CJK slices and fetches those used before from the new folder', () => {
    const p = plan(build, [
      'assets/cjk-NEWNEWNE/cjk-bold-9c.woff',
      'assets/cjk-OLDOLDOL/cjk-bold-9c.woff',
      'assets/cjk-OLDOLDOL/cjk-regular-2ab.woff',
    ]);
    expect(p.refresh).toEqual(['assets/cjk-NEWNEWNE/cjk-regular-2ab.woff']);
    // A build with no slices refreshes none.
    expect(plan({ ...build, cjk: '' }, ['assets/cjk-OLDOLDOL/cjk-bold-9c.woff']).refresh).toEqual(
      [],
    );
  });

  it('leaves files never used to be fetched on demand', () => {
    expect(plan(build, ['assets/index-OLDOLDOL.js']).refresh).toEqual([]);
  });
});

describe('retire', () => {
  it('keeps the release active until now and drops the rest', () => {
    const earlier = [
      { name: 'page-0', release: { activated: 1, assets: ['assets/a-00000000.js'] } },
      { name: 'page-1', release: { activated: 2, assets: ['assets/b-11111111.js'] } },
      // Installed but never active, e.g. replaced while it waited.
      { name: 'page-x', release: undefined },
    ];
    const stored = ['assets/a-00000000.js', 'assets/b-11111111.js', 'assets/index-AAAAAAAA.js'];
    expect(retire(build, earlier, stored)).toEqual({
      pages: ['page-0', 'page-x'],
      files: ['assets/a-00000000.js'],
    });
  });

  it("keeps its own and the previous release's CJK folders", () => {
    const earlier = [
      { name: 'page-1', release: { activated: 2, assets: [], cjk: 'assets/cjk-PREVPREV/' } },
    ];
    const stored = [
      'assets/cjk-NEWNEWNE/cjk-bold-9c.woff',
      'assets/cjk-PREVPREV/cjk-bold-9c.woff',
      'assets/cjk-OLDOLDOL/cjk-bold-9c.woff',
    ];
    expect(retire(build, earlier, stored).files).toEqual(['assets/cjk-OLDOLDOL/cjk-bold-9c.woff']);
  });

  it('keeps only its own files on the first activation', () => {
    expect(retire(build, [], ['assets/old-00000000.js'])).toEqual({
      pages: [],
      files: ['assets/old-00000000.js'],
    });
  });
});
