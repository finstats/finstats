import type { ReactNode } from 'react';
import { Icon } from '@/components/ui/icon';
import { longDay } from '@/recap/format';
import { Accent, Art, Big, Eyebrow, Picture, Slide, trackOf, useScene, useStory, Words } from '@/recap/stage';
import { useYear } from '@/recap/year';
import type { IconName } from '@/finui/icons';
import { duration } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

export function RecordsScene() {
  const { recap: { records }, voice } = useYear();
  const story = useStory();
  const { biggest_binge: binge, longest_play: long, longest_streak: streak, most_rewatched: again } = records;
  useScene(() => {
    if (binge) story.music(trackOf({ image_item_id: binge.image_item_id, name: binge.series_name }));
  });

  return (
    <Slide className="st-split">
      <Words>
        <Eyebrow>{t('pages.recap.play.rec_eyebrow')}</Eyebrow>
        <Big>
          {tNode(`pages.recap.play.rec_big.${voice.form}`, {
            name: voice.who,
            records: <Accent>{t('pages.recap.play.rec_word')}</Accent>,
          })}
        </Big>
      </Words>
      <Art>
        <div className="st-records">
          {binge && (
            <Record
              mark={<Picture id={binge.image_item_id} width={160} className="st-record-img" />}
              label={t('pages.recap.play.rec_binge')}
              value={binge.series_name}
            >
              {t('pages.recap.play.rec_binge_sub', {
                episodes: t('terms.episode', { count: binge.episodes }),
                day: longDay(binge.date),
              })}
            </Record>
          )}
          {!!long?.duration_s && (
            <Record mark={<Mark icon="timer" />} label={t('pages.recap.play.rec_longest')} value={duration(long.duration_s)}>
              {long.name}
            </Record>
          )}
          {streak && streak.days > 1 && (
            <Record
              mark={<Mark icon="flame" />}
              label={t('pages.recap.play.rec_streak')}
              value={t('pages.recap.play.days_n', { count: streak.days })}
            >
              {t('pages.recap.play.rec_streak_sub')}
            </Record>
          )}
          {again && (
            <Record mark={<Mark icon="repeat" />} label={t('pages.recap.play.rec_again')} value={again.name}>
              {t('pages.recap.play.rec_again_sub', { count: again.plays })}
            </Record>
          )}
        </div>
      </Art>
    </Slide>
  );
}

const Mark = ({ icon }: { icon: IconName }) => <span className="st-record-icon"><Icon name={icon} size={28} /></span>;

function Record({ mark, label, value, children }: { mark: ReactNode; label: string; value: ReactNode; children: ReactNode }) {
  return (
    <div className="st-record st-in">
      {mark}
      <div>
        <i>{label}</i>
        <strong>{value}</strong>
        <span>{children}</span>
      </div>
    </div>
  );
}
