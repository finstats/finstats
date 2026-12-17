import { Fragment, useEffect, useRef, useState } from 'react';
import type { Theme } from '@/recap/backdrop';
import { Art, Eyebrow, Line, Picture, Slide, trackOf, useScene, useSteps, useStory, Words } from '@/recap/stage';
import type { PastYear } from '@/recap/types';
import { useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import { duration } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

const THEMES: Theme[] = ['violet', 'coral', 'teal', 'gold', 'green'];

/** The time machine: the years gone by, oldest first. Going on walks them before it leaves the slide. */
export function YearsScene({ years }: { years: PastYear[] }) {
  const { voice } = useYear();
  const story = useStory();
  const chips = useRef<HTMLDivElement>(null);
  /** None until the slide is on: the first year comes in by itself, not in its turn among the rest. */
  const [at, setAt] = useState<number | null>(null);

  function show(i: number): boolean {
    const year = years[i];
    if (!year) return false;
    setAt(i);
    story.turnTo(THEMES[i % THEMES.length]!);
    story.music(trackOf(faceOf(year)));
    story.pulse(0.7);
    return true;
  }
  useScene(() => void show(0));
  useSteps({ next: () => show((at ?? -1) + 1), back: () => show((at ?? 0) - 1) });

  useEffect(() => {
    if (at === null) return;
    const behavior = story.still ? 'auto' : 'smooth';
    chips.current!.children[at]!.scrollIntoView({ inline: 'center', block: 'nearest', behavior });
  }, [at]);

  return (
    <Slide className="st-center st-years-slide">
      <Eyebrow>{t(`pages.recap.play.years_eyebrow.${voice.form}`, { name: voice.who })}</Eyebrow>
      <div className="st-split st-year-body">
        {at !== null && <YearGoneBy key={at} year={years[at]!} />}
      </div>
      <div ref={chips} className="st-years st-in">
        {years.map(({ year }, i) => (
          <button
            key={year}
            type="button"
            className={cn('st-year', i === at && 'is-on')}
            data-tap="1"
            onClick={() => show(i)}
          >
            {year}
          </button>
        ))}
      </div>
    </Slide>
  );
}

/** What stands for a year: its show, else its film. */
const faceOf = ({ show, movie }: PastYear) => show ?? movie;

function YearGoneBy({ year }: { year: PastYear }) {
  const { show, movie } = year;
  return (
    <Fragment>
      <Art>
        <div className="st-year-photo">
          <Picture id={faceOf(year)?.image_item_id} width={480} className="st-year-img" />
        </div>
      </Art>
      <Words>
        <p className="st-count st-year-num">{year.year}</p>
        {show && (
          <Line>
            {tNode('pages.recap.play.year_show', {
              title: <strong>{show.name}</strong>,
              time: <strong>{duration(show.watch_s)}</strong>,
            })}
          </Line>
        )}
        {movie && <Line>{tNode('pages.recap.play.year_movie', { title: <strong>{movie.name}</strong> })}</Line>}
        <Line>{t('pages.recap.play.year_total', { time: duration(year.watch_s) })}</Line>
      </Words>
    </Fragment>
  );
}
