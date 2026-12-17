import { useState } from 'react';
import { Art, Big, Equalizer, Eyebrow, Line, Slide, trackOf, useScene, useStory, Words } from '@/recap/stage';
import type { PlayedYear } from '@/recap/types';
import { useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import { t, tNode } from '@/lib/i18n';

/** The genres that have a title to play. */
export const genresOf = (play: PlayedYear) => play.genres.filter((genre) => genre.top_title);

/** The top genres, each with the theme of its own top title. */
export function GenresScene() {
  const { recap, voice } = useYear();
  const story = useStory();
  const play = recap.play!, genres = genresOf(play);
  const [active, setActive] = useState(0);

  function choose(i: number) {
    setActive(i);
    story.music(trackOf(genres[i]!.top_title));
  }
  useScene(() => choose(active));

  return (
    <Slide className="st-split">
      <Words>
        <Eyebrow>{t('pages.recap.play.genres_count', { count: play.genres_count || genres.length })}</Eyebrow>
        <Big>{tNode(`pages.recap.play.genres_big.${voice.form}`, { name: voice.who })}</Big>
        <Line>{t('pages.recap.play.genres_tap')}</Line>
      </Words>
      <Art>
        <ol className="st-list st-in">
          {genres.map((genre, i) => (
            <li key={genre.name}>
              <button
                type="button"
                className={cn('st-row', i === active && 'is-active')}
                data-tap="1"
                onClick={() => choose(i)}
              >
                <span className="st-row-n">{i + 1}</span>
                <span className="st-row-main">
                  <span className="st-row-name">{genre.name}</span>
                  <span className="st-row-sub">{t('pages.recap.play.genres_row', { title: genre.top_title!.name })}</span>
                </span>
                <Equalizer />
              </button>
            </li>
          ))}
        </ol>
      </Art>
    </Slide>
  );
}
