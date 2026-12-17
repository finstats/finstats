import { Children, type ReactElement, type ReactNode, useLayoutEffect, useRef } from 'react';
import { useLatest } from '@/lib/latest';

const validSpan = (value: number, max: number) => Number.isInteger(value) && value >= 1 && value <= max;

export interface SpanFieldProps {
  id: string;
  /** How many days, or months. */
  value: number;
  max: number;
  onChange: (value: number) => void;
  /** Its name for a screen reader. */
  label: string;
  /** The words around it: "Last [30] days". */
  sentence: (field: ReactElement) => ReactNode;
}

/** How far back a page looks, as a number typed into a sentence. It counts once it is meant: on Enter, when the field is
 *  left, or at a press of its arrows, not at every digit on the way. A number that cannot be gives the last one back. */
export function SpanField({ id, value, max, onChange, label, sentence }: SpanFieldProps) {
  const field = useRef<HTMLInputElement>(null);

  const commit = useLatest(() => {
    const next = Number(field.current!.value);
    if (validSpan(next, max) && next !== value) onChange(next);
    else field.current!.value = String(value);
  });

  // The browser's own `change`, which comes when a value is meant. React's onChange is its `input`, at every digit.
  useLayoutEffect(() => {
    const input = field.current!, meant = () => commit.current();
    input.addEventListener('change', meant);
    return () => input.removeEventListener('change', meant);
  }, []);

  const words = sentence(
    <input
      ref={field}
      className="simple-days__field"
      id={id}
      type="number"
      min={1}
      max={max}
      defaultValue={value}
      aria-label={label}
      onKeyDown={(event) => { if (event.key === 'Enter') commit.current(); }}
    />,
  );
  // Each run of words is an item of the label's row, the space between them the row's own.
  return (
    <label className="simple-days" htmlFor={id}>
      {Children.map(words, (part) => {
        if (typeof part !== 'string') return part;
        return part.trim() && <span>{part.trim()}</span>;
      })}
    </label>
  );
}
