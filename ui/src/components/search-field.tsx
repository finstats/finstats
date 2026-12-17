import { type InputHTMLAttributes, useEffect, useState } from 'react';
import { Icon } from '@/components/ui/icon';
import { cn } from '@/finui/cn';
import { debounce } from '@/lib/format';
import { useLatest } from '@/lib/hooks';

/** A pause in the typing long enough to search on. */
const PAUSE_MS = 250;

export interface SearchFieldProps extends Omit<InputHTMLAttributes<HTMLInputElement>, 'value' | 'size'> {
  /** What is searched for as it opens. */
  value?: string;
  /** Told what to search for, without spaces around it, once the typing pauses. */
  onSearch: (text: string) => void;
  /** Its name for a screen reader. */
  label: string;
  /** Small, to sit beside a card's title. */
  small?: boolean;
}

/** A field that narrows the list under it as somebody types. */
export function SearchField({ value = '', onSearch, label, small, className, ...input }: SearchFieldProps) {
  const [typed, setTyped] = useState(value);
  const latest = useLatest(onSearch);
  const [search] = useState(() => debounce((text: string) => latest.current(text.trim()), PAUSE_MS));
  useEffect(() => () => search.cancel(), [search]);

  return (
    <div className={cn('fui-field__search', small && 'fui-field__search--sm', className)}>
      <Icon name="search" size={14} />
      <input
        className="fui-field__input fui-field__input--search"
        type="search"
        autoComplete="off"
        {...input}
        aria-label={label}
        value={typed}
        onChange={(event) => {
          setTyped(event.currentTarget.value);
          search(event.currentTarget.value);
        }}
      />
    </div>
  );
}
