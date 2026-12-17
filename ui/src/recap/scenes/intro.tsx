import { Accent, Big, Line, Slide } from '@/recap/stage';
import { periodOf, useYear } from '@/recap/year';
import { t, tNode } from '@/lib/i18n';
import { me } from '@/lib/state';

export function IntroScene() {
  const { recap, voice } = useYear();
  // Your own story says your first name.
  const name = voice.form === 'you' ? me().name.split(/\s+/)[0] || t('pages.recap.play.you_fallback') : voice.who;
  const period = { year: periodOf(recap) };
  return (
    <Slide className="st-center">
      <div className="st-orb st-in">
        <img src="/assets/mark-dark.svg" alt="" className="st-orb-mark" />
      </div>
      <Big>{tNode(`pages.recap.play.intro_title.${voice.form}`, { name: <Accent>{name}</Accent> })}</Big>
      <Line>
        {recap.in_progress ? t('pages.recap.play.intro_line_so_far', period) : t('pages.recap.play.intro_line', period)}
      </Line>
    </Slide>
  );
}
