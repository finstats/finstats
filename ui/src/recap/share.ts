// The story's last card as a picture to keep or send: drawn on a canvas at 1080 × 1920 (a phone's story size), in the
// story's own colours and type, with the year's top show's poster. Shared through the phone's share sheet where there is
// one, downloaded where there is not. Like every card FinStats draws, it names nobody: a person's name on a picture that
// leaves the app is not FinStats' to send ("Recap" in DECISIONS).

import { imgItem } from '@/lib/api';
import { num } from '@/lib/format';
import { t } from '@/lib/i18n';
import { loadPicture, readPalette } from './draw';
import { hoursOf } from './format';
import type { PlayedYear, Title } from './types';
import { periodOf, type Year } from './year';

const WIDTH = 1080, HEIGHT = 1920;
/** The two columns everything under the poster stands in. */
const LEFT = 110, RIGHT = 570;
/** A poster stands: two wide, three high. */
const POSTER = { width: 520, height: 780, x: (WIDTH - 520) / 2, y: 150 };

const text = (weight: number, size: number) => `${weight} ${size}px "Inter Variable", sans-serif`;
const display = (weight: number, size: number) => `${weight} ${size}px "Outfit Variable", sans-serif`;

/** The year's picture: its most watched show, else its most watched film. */
export const heroOf = (play: PlayedYear): Title | undefined => play.shows[0] ?? play.movies[0];

/** Text cut to fit `width`, with an ellipsis. */
function fit(g: CanvasRenderingContext2D, words: string, width: number): string {
  if (g.measureText(words).width <= width) return words;
  let cut = words;
  while (cut.length > 1 && g.measureText(`${cut}…`).width > width) cut = cut.slice(0, -1);
  return `${cut}…`;
}

async function drawCard({ recap, voice }: Year): Promise<HTMLCanvasElement> {
  const canvas = document.createElement('canvas');
  canvas.width = WIDTH;
  canvas.height = HEIGHT;
  const g = canvas.getContext('2d')!;
  const play = recap.play!, hero = heroOf(play);
  const inks = readPalette(document.body, ({ css }) => ({
    stage: css('stage'),
    ink: css('ink'),
    soft: css('ink-soft'),
    faint: css('ink-faint'),
    lights: [css('green-1'), css('green-2'), css('green-3')] as const,
  }));
  const [first, second, third] = inks.lights;
  const [picture] = await Promise.all([
    loadPicture(hero?.image_item_id ? imgItem(hero.image_item_id, 480) : null),
    Promise.all([document.fonts.load(display(800, 80)), document.fonts.load(text(500, 40))]).catch(() => {}),
  ]);

  g.fillStyle = inks.stage;
  g.fillRect(0, 0, WIDTH, HEIGHT);
  // Light from three corners, the backdrop's bands as glows.
  g.globalAlpha = 0.55;
  const glows = [[0, 0, 900, second], [WIDTH, 380, 760, first], [WIDTH * 0.3, HEIGHT, 900, third]] as const;
  for (const [x, y, radius, colour] of glows) {
    const glow = g.createRadialGradient(x, y, 0, x, y, radius);
    glow.addColorStop(0, colour);
    glow.addColorStop(1, 'transparent');
    g.fillStyle = glow;
    g.fillRect(0, 0, WIDTH, HEIGHT);
  }
  g.globalAlpha = 1;

  drawPoster(g, picture, second);

  const list = (x: number, y: number, label: string, names: string[]) => {
    g.fillStyle = inks.faint;
    g.font = text(600, 30);
    g.fillText(label, x, y);
    g.fillStyle = inks.ink;
    g.font = text(700, 40);
    names.forEach((name, i) => g.fillText(fit(g, `${i + 1}  ${name}`, 400), x, y + 64 + i * 58));
  };
  const figure = (x: number, y: number, label: string, value: string) => {
    g.fillStyle = inks.faint;
    g.font = text(600, 30);
    g.fillText(label, x, y);
    g.fillStyle = third;
    g.font = display(800, 84);
    g.fillText(fit(g, value, 420), x, y + 92);
  };
  const top = POSTER.y + POSTER.height + 110, below = top + 420;
  const namesOf = (titles: Title[]) => titles.slice(0, 5).map((title) => title.name ?? '');
  list(LEFT, top, t('pages.recap.play.sum_shows'), namesOf(play.shows));
  list(RIGHT, top, t('pages.recap.play.sum_movies'), namesOf(play.movies));
  figure(LEFT, below, t('pages.recap.play.sum_hours'), num(hoursOf(recap.totals.watch_s)));
  if (recap.persona && voice.form !== 'server') {
    figure(RIGHT, below, t('pages.recap.play.sum_viewer'), t(`pages.recap.persona.name.${recap.persona.key}`));
  } else {
    figure(RIGHT, below, t('pages.recap.plays_label'), num(recap.totals.plays));
  }

  g.fillStyle = inks.soft;
  g.font = text(600, 32);
  g.fillText(t('pages.recap.play.sum_foot', { year: periodOf(recap) }), LEFT, HEIGHT - 110);
  return canvas;
}

/** The poster, filling its frame; without one, the frame in a colour of the story. */
function drawPoster(g: CanvasRenderingContext2D, picture: HTMLImageElement | null, instead: string) {
  const { x, y, width, height } = POSTER;
  g.save();
  g.beginPath();
  g.roundRect(x, y, width, height, 36);
  g.clip();
  if (picture) {
    const scale = Math.max(width / picture.width, height / picture.height);
    const drawnWidth = picture.width * scale, drawnHeight = picture.height * scale;
    g.drawImage(picture, x + (width - drawnWidth) / 2, y + (height - drawnHeight) / 2, drawnWidth, drawnHeight);
  } else {
    g.fillStyle = instead;
    g.fillRect(x, y, width, height);
  }
  g.restore();
}

/** Draws the card and hands it over: the share sheet on a phone, a download elsewhere. */
export async function saveCard(year: Year): Promise<void> {
  const canvas = await drawCard(year);
  const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done, 'image/png'));
  if (!blob) return;
  const period = year.recap.year === 'last12' ? 'last-12-months' : year.recap.year;
  const file = new File([blob], `finstats-${period}.png`, { type: 'image/png' });

  if (navigator.canShare?.({ files: [file] }) && matchMedia('(pointer: coarse)').matches) {
    const title = t('pages.recap.play.story_aria', { year: periodOf(year.recap) });
    const shared = await navigator.share({ files: [file], title }).then(() => true, () => false);
    if (shared) return;   // else it was closed, or refused: download it
  }
  const link = document.createElement('a');
  link.href = URL.createObjectURL(blob);
  link.download = file.name;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(link.href), 2000);
}
