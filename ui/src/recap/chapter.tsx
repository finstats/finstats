// What the chapters are made of: the chapter itself (a headline with one accented word, a sentence that carries the
// figures, the chapter's word standing faint behind it) and the lists several of them have.

import type { ReactNode } from 'react';
import { Icon } from '@/components/ui/icon';
import { Poster } from '@/components/media';
import { cn } from '@/finui/cn';
import type { IconName } from '@/finui/icons';
import { t } from '@/lib/i18n';
import { RevealedProvider, useReveal, useTurns } from './reveal';
import type { TitleRef } from './types';

/** The one word of a headline that is lit. */
export const Accent = ({ children }: { children: ReactNode }) => <em className="rc-accent">{children}</em>;
/** The end of a lead, said more quietly. */
export const Tail = ({ children }: { children: ReactNode }) => <i className="rc-tail">{children}</i>;

/** Why a chapter's end of a sentence is there, or the full stop that ends it without one. */
export const orStop = (tail: ReactNode) => (tail ? <Tail>{tail}</Tail> : t('pages.recap.full_stop'));

export const Eyebrow = ({ icon, children }: { icon: IconName; children: ReactNode }) => (
  <p className="rc-eyebrow">
    <Icon name={icon} size={15} />
    <span>{children}</span>
  </p>
);

interface Figure { value: ReactNode; label: ReactNode }

export interface ChapterProps {
  id: string;
  icon: IconName;
  /** What the chapter is about: the line over the headline, and its name to a screen reader. */
  eyebrow: string;
  /** Its word, huge and faint behind everything. Decoration only. */
  mark: string;
  title: ReactNode;
  /** The sentence under the headline. */
  lead?: ReactNode;
  /** Big figures over small capitals. */
  figures?: (Figure | null | false)[];
  className?: string;
  children?: ReactNode;
}

export function Chapter({ id, icon, eyebrow, mark, title, lead, figures, className, children }: ChapterProps) {
  const { ref, shown } = useReveal<HTMLElement>();
  useTurns(ref, ':scope > :not(.rc-mark)', '--i');

  return (
    <section
      ref={ref}
      className={cn('rc-chapter rc-reveal', className, shown && 'is-in')}
      id={`rc-${id}`}
      aria-label={eyebrow}
    >
      <RevealedProvider value={shown}>
        <span className="rc-mark" aria-hidden="true">{mark}</span>
        <Eyebrow icon={icon}>{eyebrow}</Eyebrow>
        <h2 className="rc-title">{title}</h2>
        {lead && <p className="rc-lead">{lead}</p>}
        {figures && <Figures figures={figures.filter((figure) => !!figure)} />}
        {children}
      </RevealedProvider>
    </section>
  );
}

const Figures = ({ figures }: { figures: Figure[] }) => (
  <dl className="rc-stats">
    {figures.map(({ value, label }, i) => (
      <div key={i}>
        <dd>{value}</dd>
        <dt>{label}</dt>
      </div>
    ))}
  </dl>
);

/** A title's name, and the way to its page while it is in the library. */
export function TitleLink({ title, className }: { title: TitleRef & { item_exists?: boolean }; className?: string }) {
  const name = title.name || t('pages.recap.unknown_title');
  if (!title.id || title.item_exists === false) return <span className={className}>{name}</span>;
  return <a className={cn('rc-link', className)} href={`/items/${title.id}`}>{name}</a>;
}

interface Ranked { name: string; watch_s: number }

/** Ranked horizontal bars, one hue, the value at the end. */
export function RankBars<Row extends Ranked>({ rows, value }: { rows: Row[]; value: (row: Row) => string }) {
  const max = Math.max(1, ...rows.map((row) => row.watch_s));
  return (
    <div className="rc-rankbars" role="list">
      {rows.map((row) => (
        <div key={row.name} className="rc-rankbar" role="listitem">
          <span className="rc-rankbar-name">{row.name || t('common.unknown')}</span>
          <span className="rc-rankbar-track">
            <span className="rc-rankbar-fill" style={{ width: `${Math.max(1, (row.watch_s / max) * 100)}%` }} />
          </span>
          <span className="rc-rankbar-val mono">{value(row)}</span>
        </div>
      ))}
    </div>
  );
}

/** A row of posters with their names under them. */
export const PosterRow = ({ children }: { children: ReactNode }) => <ul className="rc-posterrow">{children}</ul>;

export interface PosterRowItemProps {
  image: string | null | undefined;
  name: string | null | undefined;
  /** Its page; without one the name is words alone. */
  href?: string | null;
  note?: string;
}

export function PosterRowItem({ image, name, href, note }: PosterRowItemProps) {
  const said = name || t('pages.recap.unknown_show');
  return (
    <li>
      <Poster id={image} name={name} width={300} className="rc-posterrow-poster" />
      {href
        ? <a className="rc-link rc-posterrow-name" href={href}>{said}</a>
        : <span className="rc-posterrow-name">{said}</span>}
      {note && <span className="rc-note">{note}</span>}
    </li>
  );
}
