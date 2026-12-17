import { useState } from 'react';
import { Icon } from '@/components/ui/icon';
import { indexOfMax, monthName } from '@/recap/format';
import { Art, Big, Eyebrow, Picture, Slide, trackOf, useSteps, useStory, Words } from '@/recap/stage';
import type { PlayedPerson, PlayedShow, TitleRef } from '@/recap/types';
import { useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import { duration } from '@/lib/format';
import { t } from '@/lib/i18n';

interface Row {
  id: string;
  name: string;
  sub?: string | null;
  picture: string | null | undefined;
  seconds: number;
  months: number[];
  /** The title whose theme plays when the row is opened. */
  title?: TitleRef | null;
}

interface TopListProps {
  title: string;
  rows: Row[];
  /** A value of the months, with what it counts. */
  unit: (value: number) => string;
  /** People's pictures are round. */
  round?: boolean;
}

export function ShowListScene({ shows }: { shows: PlayedShow[] }) {
  const { voice } = useYear();
  return (
    <TopList
      title={t(`pages.recap.play.shows_list.${voice.form}`, { name: voice.who })}
      rows={shows.map((show) => ({
        id: show.id!,
        name: show.name || t('pages.recap.unknown_title'),
        sub: show.sub,
        picture: show.image_item_id,
        seconds: show.watch_s,
        months: show.months,
        title: show,
      }))}
      unit={(plays) => t('terms.play', { count: plays })}
    />
  );
}

export function ActorListScene({ people }: { people: PlayedPerson[] }) {
  const { voice } = useYear();
  return (
    <TopList
      title={t(`pages.recap.play.actors_list.${voice.form}`, { name: voice.who })}
      rows={people.map((person) => ({
        id: person.id,
        name: person.name || t('pages.recap.unknown_title'),
        picture: person.has_image ? person.id : null,
        seconds: person.watch_s,
        months: person.months,
        title: person.top_title,
      }))}
      unit={(minutes) => (minutes < 60 ? duration(minutes * 60) : t('pages.recap.hours', { count: Math.round(minutes / 60) }))}
      round
    />
  );
}

/** A ranked list of five, with all of it behind "See all". A row opens on its months. */
function TopList({ title, rows, unit, round }: TopListProps) {
  const [all, setAll] = useState(false);
  useSteps({
    close() {
      if (all) setAll(false);
      return all;
    },
  });

  const list = (some: Row[], className?: string) => some.map((row, i) => (
    <ListRow key={row.id} row={row} rank={i + 1} unit={unit} round={round} className={className} />
  ));
  return (
    <Slide className="st-split st-listy">
      <Words>
        <Eyebrow>{t('pages.recap.play.top_n', { count: rows.length })}</Eyebrow>
        <Big>{title}</Big>
        {rows.length > 5 && (
          <button type="button" className="st-pill st-in" data-tap="1" onClick={() => setAll(true)}>
            <Icon name="listOrdered" size={15} />
            {t('pages.recap.play.see_all', { count: rows.length })}
          </button>
        )}
      </Words>
      <Art>
        <ol className="st-list">{list(rows.slice(0, 5), 'st-in')}</ol>
      </Art>
      <div className={cn('st-sheet', all && 'is-open')} role="dialog" aria-label={title} data-tap="1">
        <div className="st-sheet-head">
          <h3>{title}</h3>
          <button
            type="button"
            className="st-icon-btn"
            aria-label={t('pages.recap.play.close_list')}
            onClick={() => setAll(false)}
          >
            <Icon name="x" size={18} />
          </button>
        </div>
        <ol className="st-list st-list-full">{list(rows)}</ol>
      </div>
    </Slide>
  );
}

interface ListRowProps extends Pick<TopListProps, 'unit' | 'round'> { row: Row; rank: number; className?: string }

function ListRow({ row, rank, unit, round, className }: ListRowProps) {
  const story = useStory();
  const [open, setOpen] = useState(false);
  function toggle() {
    setOpen(!open);
    const track = trackOf(row.title);
    if (track) story.music(track);
  }
  return (
    <li className={cn(className, open && 'is-open') || undefined} style={{ '--i': rank - 1 }}>
      <button type="button" className="st-row" data-tap="1" onClick={toggle}>
        <span className="st-row-n">{rank}</span>
        <Picture id={row.picture} width={120} className={cn('st-row-img', round && 'is-round')} />
        <span className="st-row-main">
          <span className="st-row-name">{row.name}</span>
          {row.sub && <span className="st-row-sub">{row.sub}</span>}
        </span>
        <span className="st-row-val">{duration(row.seconds)}</span>
        <Icon name="chevronDown" size={16} className="st-row-more" />
      </button>
      <div className="st-row-open">
        <MonthBars values={row.months} unit={unit} />
      </div>
    </li>
  );
}

/** The twelve months of one row. */
function MonthBars({ values, unit }: { values: number[]; unit: (value: number) => string }) {
  const max = Math.max(1, ...values), peak = indexOfMax(values);
  const nameOf = (month: number) => monthName(new Date(2024, month, 1));
  return (
    <div className="st-minibars">
      <div className="st-minibars-in">
        {values.map((value, month) => (
          <span
            key={month}
            className={cn('st-minibar', month === peak && 'is-peak')}
            title={`${nameOf(month)}: ${unit(value)}`}
            style={{ '--h': value / max }}
          />
        ))}
        <span className="st-minibars-peak">
          {values[peak]! > 0 && `${t('pages.recap.play.most_in', { month: nameOf(peak) })} · ${unit(values[peak]!)}`}
        </span>
      </div>
    </div>
  );
}
