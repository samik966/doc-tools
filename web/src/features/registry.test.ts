import { describe, expect, it } from 'vitest';
import { categories, tools } from './registry';

describe('tool registry', () => {
  it('discovers at least one tool', () => {
    expect(tools.length).toBeGreaterThan(0);
  });

  it('has unique kebab-case ids', () => {
    const ids = tools.map((t) => t.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const id of ids) expect(id).toMatch(/^[a-z0-9]+(-[a-z0-9]+)*$/);
  });

  it('puts every tool in a known category', () => {
    const known = new Set(categories.map((c) => c.id));
    for (const tool of tools) expect(known.has(tool.category)).toBe(true);
  });
});
