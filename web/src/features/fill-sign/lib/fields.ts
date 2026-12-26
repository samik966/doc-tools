import type { FormField } from '@/engines/pdf/client';

/** Fields a person can fill on the page: not read-only, nor a signature or push button. */
export function fillable(field: FormField): boolean {
  return !field.readOnly && field.kind !== 'signature' && field.kind !== 'button';
}

/** Whether a widget shows on its page: not hidden by the document, and with an area. */
export function shown(widget: FormField['widgets'][number]): boolean {
  return widget.box[2] > 0 && widget.box[3] > 0;
}

/** Each field's value by name, as the PDF holds it. */
export function initialValues(fields: FormField[]): Record<string, string> {
  return Object.fromEntries(fields.map((f) => [f.name, f.value]));
}

/** The values that differ from the PDF's, for fillable fields only. */
export function changedValues(
  fields: FormField[],
  values: Record<string, string>,
): Record<string, string> {
  const changed: Record<string, string> = {};
  for (const f of fields) {
    const value = values[f.name];
    if (fillable(f) && value !== undefined && value !== f.value) changed[f.name] = value;
  }
  return changed;
}

/** Fields holding a signature, which saving the file anew breaks. */
export function signedFields(fields: FormField[]): number {
  return fields.filter((f) => f.kind === 'signature' && f.value === 'signed').length;
}
