// The row of filters above everything they scope: the range and the people, and whatever else a page narrows by.

import { type ReactNode, useEffect, useRef, useState } from 'react';
import { Combobox, type ComboboxOption } from '@/components/ui/combobox';
import { RangePicker } from '@/components/ui/date-range';
import { cn } from '@/finui/cn';
import { daysAsChosen } from '@/lib/day-fields';
import { useListener, useSignal } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import { type Period, RANGES, recentSpans } from '@/lib/period';
import { can, state, userList } from '@/lib/state';

export interface RangeControlProps {
  value: Period;
  onChange: (period: Period) => void;
}

/** How far back a page looks: one of the usual ranges, or the days somebody picks. */
export function RangeControl({ value, onChange }: RangeControlProps) {
  return (
    <RangePicker
      label={t('common.time_range')}
      value={value}
      presets={RANGES.map((range) => ({ value: range.value, label: range.label, title: range.long }))}
      customBefore={0}
      min={state.user?.first_day ?? undefined}
      recent={recentSpans()}
      onChange={onChange}
      {...daysAsChosen()}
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
  period: Period;
  onPeriod: (period: Period) => void;
  /** The people picked; without `onUser` nobody can be. */
  userId?: string | null;
  onUser?: (userId: string) => void;
  /** More controls. */
  children?: ReactNode;
}

export function FilterBar({ period, onPeriod, userId, onUser, children }: FilterBarProps) {
  return (
    <StickyFilters>
      <div className="filters-scope">
        <RangeControl value={period} onChange={onPeriod} />
        {onUser && can('see_everyone') && <UserPicker value={userId ?? ''} onChange={onUser} multiple />}
      </div>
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
