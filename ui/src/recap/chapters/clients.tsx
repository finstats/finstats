import { Accent, Chapter } from '@/recap/chapter';
import { useYear } from '@/recap/year';
import { pct } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';

/** The apps it was watched on. */
export function Clients() {
  const { recap, voice } = useYear();
  const apps = (recap.clients ?? []).filter((app) => app.name);
  if (!apps.length) return null;

  return (
    <Chapter
      id="clients"
      icon="monitor"
      eyebrow={t(`pages.recap.clients_eyebrow.${voice.form}`, { name: voice.who })}
      mark={t('pages.recap.clients_mark')}
      title={tNode('pages.recap.clients_title', { app: <Accent>{apps[0]!.name}</Accent> })}
    >
      <ul className="rc-chips">
        {apps.map((app) => (
          <li key={app.name} className="rc-chip">
            <span className="rc-chip-name">{app.name}</span>
            <span className="rc-chip-val mono">
              {t('pages.recap.of_plays', { pct: pct(app.plays / recap.totals.plays) })}
            </span>
          </li>
        ))}
      </ul>
    </Chapter>
  );
}
