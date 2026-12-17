import { Button } from '@/components/ui/button';
import { Icon } from '@/components/ui/icon';
import { Modal } from '@/components/ui/modal';
import { qs } from '@/lib/api';
import { type DialogProps, openDialog } from '@/lib/dialogs';
import { t, tOr } from '@/lib/i18n';
import type { Recap } from './types';

/** Which year and whose; what is '' is the server's to choose. */
export interface Wanted { year: string; user: string; scope: string }
/** The same, as the API is asked for it. */
export const params = ({ year, user, scope }: Wanted) => ({ year, user_id: scope ? '' : user, scope });

/** Every card of the year, to look at and to save. Cards name nobody but the server; a login name never goes on one. */
export function openCards(recap: Recap, wanted: Wanted) {
  const query = qs(params({ ...wanted, year: String(recap.year) }));
  openDialog((dialog) => <Cards {...dialog} chapters={recap.story ?? []} year={String(recap.year)} query={query} />);
}

function Cards({ open, onClose, chapters, year, query }: DialogProps & { chapters: string[]; year: string; query: string }) {
  return (
    <Modal open={open} onClose={onClose} title={t('pages.recap.cards_title')} wide className="story-modal">
      <div className="story-body">
        <p className="fui-field__help">{t('pages.recap.cards_help')}</p>
        <ol className="story-grid">
          {chapters.map((chapter) => {
            const name = tOr(`pages.recap.card.${chapter}`, chapter), src = `/api/recap/cards/${chapter}${query}`;
            return (
              <li key={chapter}>
                <img
                  src={src}
                  alt={t('pages.recap.card_alt', { card: name })}
                  loading="lazy"
                  decoding="async"
                  width={1080}
                  height={1920}
                />
                <span className="fui-field__help">
                  {name} · <a href={src} download={`finstats-${year}-${chapter}.png`}>{t('pages.recap.download')}</a>
                </span>
              </li>
            );
          })}
        </ol>
        <div className="form-actions">
          <Button variant="primary" href={`/api/recap/cards.zip${query}`} download={`finstats-${year}.zip`}>
            <Icon name="download" size={13} />
            {t('pages.recap.download_all')}
          </Button>
        </div>
      </div>
    </Modal>
  );
}
