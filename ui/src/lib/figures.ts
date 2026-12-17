// The figure in a stat tile, moving from what it said to what it says. FinMotion's odometer reads a figure from the right,
// character by character, so "39h 55m" becoming "6d 14h" swapped letters where they stood and changed its width with them.
// This one goes unit by unit: hours stay hours, roll and slide to their place, and the minutes fade. The figure has its new
// width from the start and only transforms move, so nothing beside it shifts.
//
// As in FinMotion, the text is never touched: what moves is laid over it and taken away again.

import { reels } from '@/components/motion/odometer.plan';
import type { Part } from '@/components/motion/motion';
import { ended, gap, play, still, type Stop, whenSeen } from '@/finmotion/motion';

// Digits, with what a language writes between thousands and before decimals.
const NUMBER = /\d+(?:[.,\u00a0\u202f’]\d+)*/g;

export interface Unit {
  /** Which unit it is, so that hours stay hours wherever in the figure they stand. */
  key: string;
  number: string;
  /** What is written after the number, its spaces too. */
  unit: string;
}

/** A figure's numbers, each with the unit after it: "6d 14h" is 6 "d ", 14 "h". What stands before the first is a unit
 *  alone. */
export function unitsOf(text: string): Unit[] {
  const numbers = [...text.matchAll(NUMBER)];
  if (!numbers.length) return [{ key: 'text', number: '', unit: text }];
  const units = numbers.map((found, i) => {
    const unit = text.slice(found.index + found[0].length, numbers[i + 1]?.index);
    return { key: numbers.length === 1 ? 'one' : unit.trim() || String(i), number: found[0], unit };
  });
  const before = text.slice(0, numbers[0]!.index);
  return before ? [{ key: 'before', number: '', unit: before }, ...units] : units;
}

/** A number or a unit, as it is laid over the figure. */
interface Piece {
  id: string;
  isNumber: boolean;
  text: string;
  el: HTMLElement;
}

// FinMotion's own columns and reels (odometer.css): a character is drawn by the stylesheet from an attribute, so what is
// laid over the figure adds nothing to what the page says.
function span(className: string, ...children: HTMLElement[]): HTMLElement {
  const el = document.createElement('span');
  el.className = className;
  el.append(...children);
  return el;
}
function characters(text: string): HTMLElement[] {
  return [...text].map((character) => {
    const column = span('fm-odometer__col');
    column.dataset.char = character;
    return column;
  });
}

function piecesOf(figure: string): Piece[] {
  return unitsOf(figure)
    .flatMap(({ key, number, unit }) => [
      { id: `${key} number`, isNumber: true, text: number },
      { id: `${key} unit`, isNumber: false, text: unit },
    ])
    .filter(({ text }) => text)
    .map((piece) => ({ ...piece, el: span('figure__piece', ...characters(piece.text)) }));
}

/** Where pieces stand when `drawn` holds them, in px from its left edge. */
function placed(drawn: HTMLElement, pieces: Piece[]) {
  drawn.replaceChildren(...pieces.map((piece) => piece.el));
  return new Map(pieces.map((piece) => [piece.id, { ...piece, left: piece.el.offsetLeft, width: piece.el.offsetWidth }]));
}

/** A reel's place for a digit, from −10 to 19: a roll may go past either end of one round. */
const reelAt = (digit: number) => `translateY(calc(${-(digit + 10)} * var(--fm-odometer-line)))`;

/** Rolls the digits of `piece` from what its number said before; from zeros when it was not there. The last digit goes
 *  quickest. */
function rollDigits(piece: Piece, before: string | undefined): Animation[] {
  const plan = reels(before ?? piece.text.replace(/\d/g, '0'), piece.text);
  const columns = [...piece.el.children] as HTMLElement[];
  const between = gap('drift', piece.el) * 1.5;

  return plan.flatMap((reel, i) => {
    if (reel.kind === 'char') return [];
    const digits = span('fm-odometer__reel');
    digits.style.transform = reelAt(Number(reel.char));
    columns[i]!.append(digits);

    const played: Animation[] = [];
    const fromRight = plan.length - 1 - i;
    // A digit the number did not have comes in where, for now, something else still stands.
    const added = before !== undefined && i < plan.length - before.length;
    if (added) played.push(play(columns[i]!, [{ opacity: 0 }, { opacity: 0, offset: 0.35 }, { opacity: 1 }], 'settle'));
    if (reel.from !== reel.to) {
      const frames = [{ transform: reelAt(reel.from) }, { transform: reelAt(reel.to) }];
      played.push(play(digits, frames, fromRight === 0 ? 'snap' : 'drift', { delay: fromRight * between, fill: 'backwards' }));
    }
    return played;
  });
}

/** Moves the figure `value` says from `before`. Answers what ends it at once, the figure standing. */
function moveFigure(value: HTMLElement, before: string): Stop {
  const drawn = span('figure__drawn'), over = span('fm-odometer__reels figure', drawn);
  over.setAttribute('aria-hidden', 'true');
  const pieces = piecesOf(value.textContent ?? '');
  value.append(over);
  value.dataset.fmRolling = '';
  const was = placed(drawn, piecesOf(before));
  const is = placed(drawn, pieces);
  const played: Animation[] = [];

  /** What is no longer said fades where it stood, on its way `dx` px along. */
  function fade(text: string, left: number, dx: number) {
    const ghost = span('figure__ghost', ...characters(text));
    ghost.style.left = `${left}px`;
    drawn.append(ghost);
    played.push(play(ghost, [{ opacity: 1, transform: 'none' }, { opacity: 0, transform: `translateX(${dx}px)` }], 'snap'));
  }

  for (const piece of is.values()) {
    const { el, text, isNumber, left, width } = piece;
    const old = was.get(piece.id);
    if (isNumber) played.push(...rollDigits(piece, old?.text));
    if (!old) {
      played.push(play(el, [{ opacity: 0, transform: 'translateY(.25em)' }, { opacity: 1, transform: 'none' }], 'settle'));
      continue;
    }
    // A number keeps its last digit in place, a unit its first letter.
    const dx = isNumber ? old.left + old.width - left - width : old.left - left;
    if (Math.abs(dx) > 0.5) played.push(play(el, [{ transform: `translateX(${dx}px)` }, { transform: 'none' }], 'settle'));
    if (isNumber && old.text.length > text.length) fade(old.text.slice(0, old.text.length - text.length), old.left, -dx);
    if (!isNumber && old.text.trim() !== text.trim()) {
      fade(old.text, old.left, -dx);
      played.push(play(el, [{ opacity: 0 }, { opacity: 1 }], 'settle'));
    }
  }
  for (const old of was.values()) if (!is.has(old.id)) fade(old.text, old.left, 0);

  const stop = () => {
    if (!over.isConnected) return;
    over.remove();
    delete value.dataset.fmRolling;
  };
  Promise.all(played.map(ended)).then(stop);
  return stop;
}

/** The figure a value says, when it is written as text: something else in a tile (a placeholder, a link) is left as it is. */
function figureOf(value: Element | null): string | null {
  const text = value?.textContent ?? '';
  const drawn = [...(value?.children ?? [])].some((child) => !child.matches('.fm-odometer__reels'));
  return drawn || !/\d/.test(text) ? null : text;
}

/** The last figure each label showed, and the tile it was in, on this page and the ones before it. */
const said = new Map<string, { figure: string; by: WeakRef<Element> }>();

/** What a tile drawn anew goes on from: what the one it takes the place of said. Two tiles of one label side by side are
 *  two figures. */
function saidBefore(label: string, tile: Element): string | null {
  const last = said.get(label);
  const by = last?.by.deref();
  return by && by !== tile && by.isConnected ? null : last?.figure ?? null;
}

/** In place of FinMotion's own `stat-tile`. */
export const figures: Part = {
  name: 'stat-tile',
  selector: '.fui-stat-tile',
  enhance(tile) {
    let label = '', figure = '';
    let fresh = true;
    let stop: Stop = () => {};

    function look() {
      const value = tile.querySelector<HTMLElement>('.fui-stat-tile__value');
      const named = tile.querySelector('.fui-stat-tile__label')?.textContent ?? '';
      const now = figureOf(value) ?? '';
      if (!value || (now === figure && named === label)) return;
      stop();
      if (!now || !named) return;
      const before = figure && named === label ? figure : saidBefore(named, tile);
      label = named;
      figure = now;
      said.set(named, { figure, by: new WeakRef(tile) });

      // Marked so, it rolls up from zero the first time it is seen.
      if (fresh && tile.classList.contains('fm-roll')) stop = whenSeen(value, () => moveFigure(value, now.replace(/\d/g, '0')));
      else if (before && before !== now && !still(tile)) stop = moveFigure(value, before);
      fresh = false;
    }

    look();
    const watch = new MutationObserver(look);
    watch.observe(tile, { childList: true, characterData: true, subtree: true });
    return () => {
      watch.disconnect();
      stop();
    };
  },
};
