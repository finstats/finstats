import { useRef, useState } from 'react';
import { Icon } from '@/components/ui/icon';
import { createCube } from '@/recap/cube';
import { Accent, Art, Big, Eyebrow, Line, Slide, useScene, useStory, Words } from '@/recap/stage';
import { useYear } from '@/recap/year';
import { cn } from '@/finui/cn';
import type { IconName } from '@/finui/icons';
import { lang, t, tNode } from '@/lib/i18n';

const SPIN_MS = 3200, TELL_MS = 3000;

/** The cube's six faces, in the order front, right, back, left, top, bottom, and the persona each one is. */
const FACES: { key: string; icon: IconName }[] = [
  { key: 'night_owl', icon: 'moon' },
  { key: 'early_bird', icon: 'sun' },
  { key: 'binge_watcher', icon: 'tv' },
  { key: 'movie_buff', icon: 'film' },
  { key: 'weekend_warrior', icon: 'calendar' },
  { key: 'music_lover', icon: 'music' },
];

/** What kind of viewer it was: a cube with a kind on each face spins and stops at theirs. */
export function PersonaScene() {
  const { recap, voice } = useYear();
  const story = useStory();
  const canvas = useRef<HTMLCanvasElement>(null);
  const [flat, setFlat] = useState(false);
  const [told, setTold] = useState(false);

  const persona = recap.persona!;
  const at = FACES.findIndex((face) => face.key === persona.key), face = Math.max(0, at);
  // A creature of habit wears its clock on every face.
  const icons = FACES.map(({ icon }) => (at < 0 ? 'clock' : icon));

  useScene(() => {
    const cube = createCube(canvas.current!, icons, story);
    if (cube) cube.spin(face, SPIN_MS); else setFlat(true);
    // After the cube: making it can take a moment, and it is told as it comes to rest.
    story.later(TELL_MS, () => {
      setTold(true);
      story.pulse();
    });
    return () => cube?.destroy();
  });

  // Inside a sentence it is a common noun: small in every language here but German.
  const said = t(`pages.recap.persona.name.${persona.key}`);
  const name = lang().startsWith('de') ? said : said.toLocaleLowerCase(lang());
  return (
    <Slide className="st-split">
      <Art>
        <div className="st-cube-stage st-in">
          {flat
            ? <FlatCube icons={icons} face={face} />
            : <canvas ref={canvas} className="st-cube-canvas" aria-hidden="true" />}
        </div>
      </Art>
      <Words className={cn('st-phase', told && 'is-gone')}>
        <Big>{t(`pages.recap.play.persona_intro.${voice.form}`, { name: voice.who })}</Big>
        <Line>{t('pages.recap.play.persona_ask')}</Line>
      </Words>
      <Words className={cn('st-phase', !told && 'is-later')}>
        <Eyebrow>{t(`pages.recap.play.persona_eyebrow.${voice.form}`, { name: voice.who })}</Eyebrow>
        <Big>{tNode(`pages.recap.play.persona_big.${voice.form}`, { name: voice.who, persona: <Accent>{name}</Accent> })}</Big>
        <Line>
          {persona.line && `${persona.line}${t('pages.recap.full_stop')}`}
          <Change />
        </Line>
      </Words>
    </Slide>
  );
}

/** How much more or less it was than the year before, when there is something to say about it. */
function Change() {
  const { totals, versus } = useYear().recap;
  if (!versus?.watch_s) return null;
  const change = (totals.watch_s - versus.watch_s) / versus.watch_s;
  if (Math.abs(change) < 0.05) return null;
  const share = <strong>{`${Math.round(Math.abs(change) * 100)}%`}</strong>;
  return <> {tNode(change > 0 ? 'pages.recap.play.persona_more' : 'pages.recap.play.persona_less', { share })}</>;
}

const SIDES = ['front', 'right', 'back', 'left', 'top', 'bottom'];
const TURNS = [[0, 0], [0, -90], [0, -180], [0, 90], [-90, 0], [90, 0]] as const;

/** The cube made of CSS faces, where there is no WebGL. */
function FlatCube({ icons, face }: { icons: IconName[]; face: number }) {
  const { still } = useStory();
  const cube = useRef<HTMLDivElement>(null);
  const [turnX, turnY] = TURNS[face]!;
  const end = `rotateX(${-14 + 720 + turnX}deg) rotateY(${24 + 1080 + turnY}deg)`;
  useScene(() => {
    if (still) return;
    cube.current!.animate(
      [{ transform: 'rotateX(-20deg) rotateY(30deg)' }, { transform: end }],
      { duration: SPIN_MS, easing: 'cubic-bezier(.15,.7,.2,1)' },
    );
  });
  return (
    <div ref={cube} className="st-cube" style={{ transform: end }}>
      {icons.map((icon, i) => (
        <div key={SIDES[i]} className={`st-face st-face-${SIDES[i]}`}><Icon name={icon} size={64} /></div>
      ))}
    </div>
  );
}
