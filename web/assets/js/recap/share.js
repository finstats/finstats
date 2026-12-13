// The story's last card as a picture to keep or send: drawn on a canvas at 1080 × 1920 (a phone's story size), in the
// story's own colours (the --story-* tokens) and type, with the year's top show's poster. Shared through the phone's
// share sheet where there is one, downloaded where there is not. Like every card FinStats draws, it names nobody: a
// person's name on a picture that leaves the app is not FinStats' to send ("Recap" in DECISIONS).

import { imgItem } from '../api.js';
import { t } from '../i18n.js';

const W = 1080, H = 1920;
const hours = (s) => Math.round((Number(s) || 0) / 3600);
const nf = () => new Intl.NumberFormat(document.documentElement.lang || undefined);

function colour(name) {
  const probe = document.createElement('span');
  probe.style.display = 'none';
  probe.style.color = `var(${name})`;
  document.body.append(probe);
  const c = getComputedStyle(probe).color;
  probe.remove();
  return c;
}

function loadImage(src) {
  return new Promise((resolve) => {
    if (!src) { resolve(null); return; }
    const i = new Image();
    i.onload = () => resolve(i);
    i.onerror = () => resolve(null);
    i.src = src;
  });
}

/** Text cut to fit `max` pixels, with an ellipsis. */
function fit(ctx, text, max) {
  if (ctx.measureText(text).width <= max) return text;
  let s = text;
  while (s.length > 1 && ctx.measureText(s + '…').width > max) s = s.slice(0, -1);
  return s + '…';
}

/** The year's picture: its most watched show, else its most watched film. */
export const heroOf = (d) => ((d.play || {}).shows || [])[0] || ((d.play || {}).movies || [])[0] || null;

/** The period as the story says it: the year, or "Last 12 months" (the answer's `last12` is an id, never shown). */
export const periodOf = (d) => (d.year === 'last12' ? t('pages.recap.last_12_months') : String(d.year));

export async function drawCard(d, v) {
  const canvas = document.createElement('canvas');
  canvas.width = W;
  canvas.height = H;
  const ctx = canvas.getContext('2d');
  const stage = colour('--story-stage'), ink = colour('--story-ink'), soft = colour('--story-ink-soft'), faint = colour('--story-ink-faint');
  const c1 = colour('--story-green-1'), c2 = colour('--story-green-2'), c3 = colour('--story-green-3');
  await Promise.all([document.fonts.load('800 80px "Outfit Variable"'), document.fonts.load('500 40px "Inter Variable"')]).catch(() => {});

  ctx.fillStyle = stage;
  ctx.fillRect(0, 0, W, H);
  // Light from three corners, the backdrop's bands as glows.
  for (const [x, y, r, c] of [[0, 0, 900, c2], [W, 380, 760, c1], [W * 0.3, H, 900, c3]]) {
    const g = ctx.createRadialGradient(x, y, 0, x, y, r);
    g.addColorStop(0, c);
    g.addColorStop(1, 'transparent');
    ctx.globalAlpha = 0.55;
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, W, H);
  }
  ctx.globalAlpha = 1;

  const p = d.play || {};
  const hero = heroOf(d);
  const pic = await loadImage(hero && hero.image_item_id ? imgItem(hero.image_item_id, 480) : null);
  // A poster stands: two wide, three high.
  const aw = 520, ah = 780, ax = (W - aw) / 2, ay = 150;
  ctx.save();
  ctx.beginPath();
  ctx.roundRect(ax, ay, aw, ah, 36);
  ctx.clip();
  if (pic) {
    const sc = Math.max(aw / pic.width, ah / pic.height);
    ctx.drawImage(pic, ax + (aw - pic.width * sc) / 2, ay + (ah - pic.height * sc) / 2, pic.width * sc, pic.height * sc);
  } else {
    ctx.fillStyle = c2;
    ctx.fillRect(ax, ay, aw, ah);
  }
  ctx.restore();

  const col = (x, y, label, rows) => {
    ctx.fillStyle = faint;
    ctx.font = '600 30px "Inter Variable", sans-serif';
    ctx.fillText(label, x, y);
    ctx.fillStyle = ink;
    ctx.font = '700 40px "Inter Variable", sans-serif';
    rows.forEach((r, i) => ctx.fillText(fit(ctx, `${i + 1}  ${r}`, 400), x, y + 64 + i * 58));
  };
  const top = ay + ah + 110;
  col(110, top, t('pages.recap.play.sum_shows'), (p.shows || []).slice(0, 5).map((x) => x.name || ''));
  col(570, top, t('pages.recap.play.sum_movies'), (p.movies || []).slice(0, 5).map((x) => x.name || ''));

  const fig = (x, y, label, value) => {
    ctx.fillStyle = faint;
    ctx.font = '600 30px "Inter Variable", sans-serif';
    ctx.fillText(label, x, y);
    ctx.fillStyle = c3;
    ctx.font = '800 84px "Outfit Variable", sans-serif';
    ctx.fillText(fit(ctx, value, 420), x, y + 92);
  };
  const tot = d.totals || {};
  const persona = d.persona && !v.server ? t(`pages.recap.persona.name.${d.persona.key}`) : null;
  fig(110, top + 420, t('pages.recap.play.sum_hours'), nf().format(hours(tot.watch_s)));
  fig(570, top + 420, persona ? t('pages.recap.play.sum_viewer') : t('pages.recap.plays_label'), persona || nf().format(tot.plays || 0));

  ctx.fillStyle = soft;
  ctx.font = '600 32px "Inter Variable", sans-serif';
  ctx.fillText(t('pages.recap.play.sum_foot', { year: periodOf(d) }), 110, H - 110);
  return canvas;
}

/** Draw the card and hand it over: the share sheet on a phone, a download elsewhere. */
export async function saveCard(d, v) {
  const canvas = await drawCard(d, v);
  const blob = await new Promise((r) => canvas.toBlob(r, 'image/png'));
  if (!blob) return;
  const name = `finstats-${d.year === 'last12' ? 'last-12-months' : d.year}.png`;
  const file = typeof File === 'function' ? new File([blob], name, { type: 'image/png' }) : null;
  if (file && navigator.canShare && navigator.canShare({ files: [file] }) && matchMedia('(pointer: coarse)').matches) {
    try { await navigator.share({ files: [file], title: t('pages.recap.play.story_aria', { year: periodOf(d) }) }); return; } catch { /* closed, or refused: download it */ }
  }
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 2000);
}
