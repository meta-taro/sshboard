/**
 * **転送の列の、画面の側の規則。**
 *
 * 実行体からの知らせは 1 件ずつ届き、順番が前後することがあります
 * （開いた直後は、いまの列を取り寄せた返事と、動いている行の知らせが競います）。
 * **どの順で届いても、行が前の状態へ戻らないこと**を見張ります。
 */
import { describe, expect, test } from 'vitest';

import {
	asQueueItems,
	fraction,
	isFinished,
	isLastOfBatch,
	isQueueItem,
	merge,
	tally,
	type QueueItem
} from './transfer-queue';

function item(over: Partial<QueueItem> = {}): QueueItem {
	return {
		id: 1,
		connection: 'a',
		direction: 'up',
		name: 'notes.txt',
		remoteDir: '/srv/app',
		state: 'waiting',
		done: 0,
		total: 100,
		failure: null,
		...over
	};
}

describe('実行体から届いたものを、そのまま信じない', () => {
	test('accepts what the queue sends', () => {
		expect(isQueueItem(item())).toBe(true);
		expect(isQueueItem(item({ total: null }))).toBe(true);
	});

	test('rejects things that are not a queue item', () => {
		expect(isQueueItem(null)).toBe(false);
		expect(isQueueItem('running')).toBe(false);
		expect(isQueueItem({ name: 'notes.txt', bytes: 7 })).toBe(false);
		expect(isQueueItem({ ...item(), state: 'exploded' })).toBe(false);
		expect(isQueueItem({ ...item(), direction: 'sideways' })).toBe(false);
	});

	test('keeps only the usable entries of a list, and survives a non-list', () => {
		expect(asQueueItems([item(), { nope: true }, item({ id: 2 })]).map((i) => i.id)).toEqual([
			1, 2
		]);
		expect(asQueueItems(undefined)).toEqual([]);
		expect(asQueueItems({})).toEqual([]);
	});
});

describe('知らせを列へ入れる', () => {
	test('adds a new item at the end without touching the list it was given', () => {
		const before = [item()];

		const after = merge(before, item({ id: 2, name: 'b.txt' }));

		expect(after.map((i) => i.id)).toEqual([1, 2]);
		expect(before).toHaveLength(1);
	});

	test('replaces the item with the same number in place', () => {
		const before = [item(), item({ id: 2 })];

		const after = merge(before, item({ state: 'running', done: 40 }));

		expect(after.map((i) => [i.id, i.state, i.done])).toEqual([
			[1, 'running', 40],
			[2, 'waiting', 0]
		]);
	});

	test('never moves an item back to an earlier state', () => {
		// 終わりの知らせのあとに、遅れた「動いている」が届いても戻さない。
		const finished = [item({ state: 'done', done: 100 })];

		expect(merge(finished, item({ state: 'running', done: 60 }))[0].state).toBe('done');
		expect(merge(finished, item({ state: 'waiting' }))[0].state).toBe('done');
	});

	test('never moves the progress backwards', () => {
		const running = [item({ state: 'running', done: 60 })];

		expect(merge(running, item({ state: 'running', done: 40 }))[0].done).toBe(60);
		expect(merge(running, item({ state: 'running', done: 80 }))[0].done).toBe(80);
	});
});

describe('進み具合', () => {
	test('is the share of the total', () => {
		expect(fraction(item({ state: 'running', done: 25, total: 100 }))).toBe(0.25);
	});

	test('is unknown while the total is unknown', () => {
		expect(fraction(item({ state: 'running', done: 25, total: null }))).toBeNull();
	});

	test('is full once done, even for an empty file', () => {
		expect(fraction(item({ state: 'done', done: 0, total: 0 }))).toBe(1);
	});

	test('never exceeds the whole', () => {
		// 送っているあいだに手元のファイルが伸びると、済んだ分が全体を超えて届く。
		expect(fraction(item({ state: 'running', done: 150, total: 100 }))).toBe(1);
	});

	test('is nothing for an empty file that has not finished', () => {
		expect(fraction(item({ state: 'running', done: 0, total: 0 }))).toBe(0);
	});
});

describe('数える', () => {
	test('tells what is still to go from what has finished', () => {
		const items = [
			item({ id: 1, state: 'done' }),
			item({ id: 2, state: 'running' }),
			item({ id: 3, state: 'waiting' }),
			item({ id: 4, state: 'failed' }),
			item({ id: 5, state: 'cancelled' })
		];

		expect(tally(items)).toEqual({ active: 2, finished: 3 });
		expect(isFinished('cancelled')).toBe(true);
		expect(isFinished('running')).toBe(false);
	});
});

describe('一覧を読み直すのは、その場所へ上げる分が全部終わったとき', () => {
	// 1 件終わるたびに読み直すと、選びかけのものがそのたびに外れる。
	test('is not the last while another upload to the same place is still to go', () => {
		const done = item({ id: 1, state: 'done' });
		const items = [done, item({ id: 2, state: 'waiting' })];

		expect(isLastOfBatch(done, items)).toBe(false);
	});

	test('is the last when the rest have finished one way or another', () => {
		const done = item({ id: 2, state: 'done' });
		const items = [item({ id: 1, state: 'failed' }), done];

		expect(isLastOfBatch(done, items)).toBe(true);
	});

	test('does not wait for other places, other connections or the other direction', () => {
		const done = item({ id: 1, state: 'done' });
		const items = [
			done,
			item({ id: 2, state: 'waiting', remoteDir: '/elsewhere' }),
			item({ id: 3, state: 'waiting', connection: 'b' }),
			item({ id: 4, state: 'running', direction: 'down' })
		];

		expect(isLastOfBatch(done, items)).toBe(true);
	});
});
