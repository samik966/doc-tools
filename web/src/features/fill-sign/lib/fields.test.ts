import { describe, expect, it } from 'vitest';
import type { FormField } from '@/engines/pdf/client';
import { changedValues, fillable, initialValues, signedFields } from './fields';

const field = (name: string, kind: FormField['kind'], value = '', readOnly = false): FormField => ({
  name,
  kind,
  value,
  options: [],
  readOnly,
  multiline: false,
  combo: false,
  multiSelect: false,
  maxLen: 0,
  widgets: [],
});

describe('form fields', () => {
  const fields = [
    field('name', 'text'),
    field('id', 'text', 'A-1', true),
    field('sign', 'signature', 'signed'),
    field('agree', 'checkbox'),
  ];

  it('sends only changed values of fields a person can fill', () => {
    expect(fields.map(fillable)).toEqual([true, false, false, true]);
    const values = { ...initialValues(fields), name: 'Ada', id: 'B-2', sign: '' };
    expect(changedValues(fields, values)).toEqual({ name: 'Ada' });
    expect(changedValues(fields, initialValues(fields))).toEqual({});
  });

  it('counts signed signature fields', () => {
    expect(signedFields(fields)).toBe(1);
  });
});
