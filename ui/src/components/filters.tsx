// The row of filters above everything they scope: the range and the people, and whatever else a page narrows by.

import { type ReactNode, useEffect, useRef, useState } from 'react';
import { Combobox, type ComboboxOption } from '@/components/ui/combobox';
import { Segmented } from '@/components/ui/segmented';
import { cn } from '@/finui/cn';
import { useListener, useSignal } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { can, RANGES, userList } from '@/lib/state';

export interface RangeControlProps {
  /** A number of days; 0 is all time. */
  value: number;
  onChange: (days: number) => void;
}

/** How far back a page looks. */
export function RangeControl({ value, onChange }: RangeControlProps) {
  return (
    <Segmented
      label={t('common.time_range')}
      value={value}
      options={RANGES.map((range) => ({ value: range.value, label: range.label, title: range.long }))}
      onChange={onChange}
    />
  );
}

export interface UserPickerProps {
  /** Somebody's id, '' for everybody; with `multiple` several, separated by commas, as an address carries them. */
  value: string;
  onChange: (value: string) => void;
  multiple?: boolean;
}

/** Whose plays a page is about. */
export function UserPicker({ value, onChange, multiple }: UserPickerProps) {
  const signal = useSignal();
  const [people, setPeople] = useState<ComboboxOption[]>();
  useEffect(() => {
    userList(signal).then(
      (users) => setPeople(users.map((user) => ({ value: user.id, label: user.name }))),
      () => {},   // without the list there is still "All users"
    );
  }, []);
  return <Combobox options={people} value={value} onChange={onChange} multiple={multiple} />;
}

export interface FilterBarProps {
  days: number;
  onDays: (days: number) => void;
  /** The people picked; without `onUser` nobody can be. */
  userId?: string | null;
  onUser?: (userId: string) => void;
  /** More controls. */
  children?: ReactNode;
}

export function FilterBar({ days, onDays, userId, onUser, children }: FilterBarProps) {
  return (
    <StickyFilters>
      <RangeControl value={days} onChange={onDays} />
      {onUser && can('see_everyone') && <UserPicker value={userId ?? ''} onChange={onUser} multiple />}
      {children}
    </StickyFilters>
  );
}

/** A row of filters that stays on screen while the page scrolls, and says when something has scrolled under it. Its parent
 *  must be the page, not a wrapper of its own height. */
export function StickyFilters({ children }: { children: ReactNode }) {
  const bar = useRef<HTMLDivElement>(null);
  const [stuck, setStuck] = useState(false);
  const looking = useRef(0);   // one look a frame, however fast the page scrolls

  const look = () => {
    looking.current = 0;
    if (!bar.current) return;
    const { top } = bar.current.getBoundingClientRect();
    setStuck(scrollY > 0 && top <= parseFloat(getComputedStyle(bar.current).top) + 0.5);
  };
  useListener(window, 'scroll', () => { looking.current ||= requestAnimationFrame(look); }, { passive: true });

  return (
    <div ref={bar} className={cn('filters filters-bar', stuck && 'is-stuck')} role="group" aria-label={t('common.filters')}>
      {children}
    </div>
  );
}
