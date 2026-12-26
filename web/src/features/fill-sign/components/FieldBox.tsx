import type { CSSProperties } from 'react';
import type { FormField } from '@/engines/pdf/client';
import { fillable } from '../lib/fields';
import styles from './FieldBox.module.css';

type Widget = FormField['widgets'][number];

interface Props {
  field: FormField;
  widget: Widget;
  value: string;
  onChange: (value: string) => void;
  /** A signature field was picked: sign into its box. */
  onSign: (widget: Widget) => void;
}

/** Positions a box given in page points, through the page's `--pt`. */
export function boxStyle([x, y, w, h]: readonly number[]): CSSProperties {
  return {
    left: `calc(var(--pt) * ${x})`,
    top: `calc(var(--pt) * ${y})`,
    width: `calc(var(--pt) * ${w})`,
    height: `calc(var(--pt) * ${h})`,
  };
}

/** A field's input over one of its widgets, at the widget's place on the page. */
export function FieldBox({ field, widget, value, onChange, onSign }: Props) {
  const [, , w, h] = widget.box;
  const label = field.name.split('.').at(-1) ?? field.name;
  // Text about as large as a viewer draws it in a box this tall, at most 12 pt.
  const style = {
    ...boxStyle(widget.box),
    fontSize: `calc(var(--pt) * ${Math.max(Math.min(h * 0.62, 12), 4)})`,
  };
  const disabled = !fillable(field);
  // The page picture already shows what can't be changed: draw nothing over it.
  if (field.kind === 'button' || (disabled && field.kind !== 'signature')) return null;

  if (field.kind === 'signature') {
    if (field.readOnly || field.value === 'signed') return null;
    return (
      <button
        type="button"
        className={`${styles.box} ${styles.sign}`}
        style={style}
        onClick={() => onSign(widget)}
      >
        Sign here
      </button>
    );
  }
  if (field.kind === 'checkbox' || field.kind === 'radio') {
    const on = widget.on ?? 'Yes';
    return (
      <input
        type="checkbox"
        role={field.kind === 'radio' ? 'radio' : undefined}
        className={`${styles.box} ${styles.check}`}
        style={{ ...style, ['--size' as string]: Math.min(w, h) }}
        aria-label={`${label}${field.kind === 'radio' ? `: ${on}` : ''}`}
        checked={value === on}
        disabled={disabled}
        // A radio button, picked again, stays on; a check box turns off.
        onChange={(e) => onChange(e.target.checked || field.kind === 'radio' ? on : '')}
      />
    );
  }
  if (field.kind === 'choice') {
    const selected = field.multiSelect ? value.split('\n') : value;
    return (
      <select
        className={styles.box}
        style={style}
        aria-label={label}
        multiple={field.multiSelect}
        value={selected}
        disabled={disabled}
        onChange={(e) =>
          onChange(
            field.multiSelect
              ? Array.from(e.target.selectedOptions, (o) => o.value).join('\n')
              : e.target.value,
          )
        }
      >
        {!field.multiSelect && !field.options.includes(value) && (
          <option value={value}>{value}</option>
        )}
        {field.options.map((o) => (
          <option key={o} value={o}>
            {o}
          </option>
        ))}
      </select>
    );
  }
  const common = {
    className: styles.box,
    style,
    'aria-label': label,
    value,
    disabled,
    maxLength: field.maxLen > 0 ? field.maxLen : undefined,
    onChange: (e: { target: { value: string } }) => onChange(e.target.value),
  };
  return field.multiline ? <textarea {...common} /> : <input type="text" {...common} />;
}
