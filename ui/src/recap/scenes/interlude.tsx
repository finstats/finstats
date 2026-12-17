// A question before an answer: words alone, over the pad.

import { Accent, Big, Line, Slide } from '@/recap/stage';
import { useYear } from '@/recap/year';
import { t, tNode } from '@/lib/i18n';

/** Before the countdown of the shows. */
export function ShowsInterlude() {
  const { recap, voice } = useYear();
  const count = recap.totals.series_count || recap.play!.shows.length;
  const shows = <Accent>{t('pages.recap.play.shows_n', { count })}</Accent>;
  return (
    <Slide className="st-center">
      <Big>{tNode(`pages.recap.play.shows_big.${voice.form}`, { name: voice.who, shows })}</Big>
      <Line>{t('pages.recap.play.countdown_cue')}</Line>
    </Slide>
  );
}

/** Before the years gone by. */
export function MachineInterlude({ year }: { year: number }) {
  const { voice } = useYear();
  return (
    <Slide className="st-center">
      <Big>{t('pages.recap.play.machine_big')}</Big>
      <Line>{t(`pages.recap.play.machine_line.${voice.form}`, { name: voice.who, year: String(year) })}</Line>
    </Slide>
  );
}
