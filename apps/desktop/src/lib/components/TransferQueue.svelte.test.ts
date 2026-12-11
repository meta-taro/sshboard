// @vitest-environment jsdom
/**
 * **転送の列の面**（人の画面の上げる・落とす）。
 *
 * 見張ること ——
 *
 * - 並んだもの・動いているもの・終わったものが、行ごとに**文字で**分かる（色だけに頼らない）
 * - 進み具合が出る。全体が分からないあいだは、嘘の割合を出さない
 * - 1 件ずつ・全部まとめて取り消せる。終わった行は片付けられる
 * - 失敗の理由は、表示の言語の文で出る（符丁から組む）
 * - 止まった行に大きさを出さない（並んでいたら、動いたと読まれる）
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invoke(...a) }));
/** 実行体からの知らせを、試験から届けるための口。 */
const handlers: Record<string, (event: { payload: unknown }) => void> = {};
vi.mock('@tauri-apps/api/event', () => ({
	listen: async (name: string, handler: (event: { payload: unknown }) => void) => {
		handlers[name] = handler;
		return () => {
			delete handlers[name];
		};
	}
}));

import { i18n } from '$lib/i18n/i18n.svelte';
import { QUEUE_EVENT, type QueueItem } from '$lib/transfer-queue';

import TransferQueue from './TransferQueue.svelte';

function item(over: Partial<QueueItem> = {}): QueueItem {
	return {
		id: 1,
		connection: 'a',
		direction: 'up',
		name: 'build.tar.gz',
		remoteDir: '/srv/app',
		state: 'waiting',
		done: 0,
		total: 4096,
		failure: null,
		...over
	};
}

let listed: unknown = [];

beforeEach(() => {
	listed = [];
	invoke.mockReset();
	invoke.mockImplementation((cmd: string) => {
		if (cmd === 'transfer_queue_list') return Promise.resolve(listed);
		if (cmd === 'transfer_clear_finished') {
			return Promise.resolve(
				(listed as QueueItem[]).filter((i) => i.state === 'waiting' || i.state === 'running')
			);
		}
		return Promise.resolve(undefined);
	});
});

afterEach(() => cleanup());

/** 面を描き、いまの列の取り寄せと購読が済むまで待つ。 */
async function shown(props: Record<string, unknown> = {}) {
	const view = render(TransferQueue, props);
	await waitFor(() => expect(handlers[QUEUE_EVENT]).toBeDefined());
	await waitFor(() => expect(invoke).toHaveBeenCalledWith('transfer_queue_list'));
	return view;
}

async function tell(payload: unknown) {
	handlers[QUEUE_EVENT]({ payload });
	// 描き直しを待つ。
	await Promise.resolve();
}

function row(name: string): HTMLElement {
	const found = screen.getByText(name).closest('li');
	if (!found) throw new Error(`${name} の行が無い`);
	return found;
}

describe('何も並んでいないとき', () => {
	test('takes no room at all', async () => {
		const { container } = await shown();

		expect(container.querySelector('section')).toBeNull();
	});

	test('survives an answer that is not a list', async () => {
		listed = undefined;

		const { container } = await shown();

		expect(container.querySelector('section')).toBeNull();
	});
});

describe('並び・動き・終わりが行ごとに分かる', () => {
	test('shows what was already queued before the screen opened', async () => {
		listed = [item({ state: 'running', done: 1024 }), item({ id: 2, name: 'next.log' })];

		await shown();

		await waitFor(() => expect(row('build.tar.gz')).toBeTruthy());
		expect(within(row('build.tar.gz')).getByText(i18n.t('queue.state.running'))).toBeTruthy();
		expect(within(row('next.log')).getByText(i18n.t('queue.state.waiting'))).toBeTruthy();
	});

	test('a new item appears when the engine announces it', async () => {
		await shown();

		await tell(item());

		await waitFor(() =>
			expect(within(row('build.tar.gz')).getByText(i18n.t('queue.state.waiting'))).toBeTruthy()
		);
	});

	test('says which way each item goes, in words for a screen reader', async () => {
		listed = [item(), item({ id: 2, name: 'today.log', direction: 'down' })];

		await shown();

		await waitFor(() => expect(row('today.log')).toBeTruthy());
		expect(within(row('build.tar.gz')).getByLabelText(i18n.t('transfer.up'))).toBeTruthy();
		expect(within(row('today.log')).getByLabelText(i18n.t('transfer.down'))).toBeTruthy();
	});

	test('progress moves as the engine reports it', async () => {
		await shown();
		await tell(item({ state: 'running', done: 1024, total: 4096 }));

		const bar = await waitFor(() => within(row('build.tar.gz')).getByRole('progressbar'));
		expect(bar.getAttribute('aria-valuenow')).toBe('25');

		await tell(item({ state: 'running', done: 2048, total: 4096 }));

		await waitFor(() => expect(bar.getAttribute('aria-valuenow')).toBe('50'));
		expect(row('build.tar.gz').textContent).toContain(
			i18n.t('queue.progress', { done: '2.0 KB', total: '4.0 KB' })
		);
	});

	test('does not invent a share while the total is unknown', async () => {
		await shown();

		await tell(item({ direction: 'down', state: 'running', done: 1024, total: null }));

		const bar = await waitFor(() => within(row('build.tar.gz')).getByRole('progressbar'));
		expect(bar.hasAttribute('aria-valuenow')).toBe(false);
		expect(row('build.tar.gz').textContent).toContain('1.0 KB');
	});

	test('a finished item says so and carries its size', async () => {
		await shown();

		await tell(item({ state: 'done', done: 4096 }));

		await waitFor(() =>
			expect(within(row('build.tar.gz')).getByText(i18n.t('queue.state.done'))).toBeTruthy()
		);
		expect(row('build.tar.gz').textContent).toContain('4.0 KB');
		expect(within(row('build.tar.gz')).queryByRole('progressbar')).toBeNull();
	});

	test('a cancelled item shows no size, so it does not read as moved', async () => {
		await shown();

		await tell(item({ state: 'cancelled', done: 2048 }));

		await waitFor(() =>
			expect(within(row('build.tar.gz')).getByText(i18n.t('queue.state.cancelled'))).toBeTruthy()
		);
		expect(row('build.tar.gz').textContent).not.toContain('KB');
	});

	test('the file name can be hidden with the rest of the destinations', async () => {
		await shown();

		await tell(item());

		await waitFor(() =>
			expect(screen.getByText('build.tar.gz').hasAttribute('data-secret')).toBe(true)
		);
	});
});

describe('失敗の理由', () => {
	test('is a sentence in the display language, with the original folded away', async () => {
		await shown();

		await tell(
			item({
				state: 'failed',
				failure: { code: 'permissionDenied', path: '/srv/app/build.tar.gz', detail: 'raw words' }
			})
		);

		const alert = await waitFor(() => within(row('build.tar.gz')).getByRole('alert'));
		expect(alert.querySelector('.sentence')?.textContent).toBe(
			i18n.t('fail.permissionDenied', { path: '/srv/app/build.tar.gz' })
		);
		expect(alert.querySelector('details')?.open).toBe(false);
		expect(alert.querySelector('details')?.textContent).toContain('raw words');
		expect(within(row('build.tar.gz')).getByText(i18n.t('queue.state.failed'))).toBeTruthy();
		expect(row('build.tar.gz').textContent).not.toContain('KB');
	});
});

describe('取り消す', () => {
	test('one item: asks the engine by its number', async () => {
		await shown();
		await tell(item({ id: 7, state: 'running', done: 10 }));

		await fireEvent.click(
			await screen.findByRole('button', { name: i18n.t('queue.cancel.one', { name: 'build.tar.gz' }) })
		);

		expect(invoke).toHaveBeenCalledWith('transfer_cancel', { id: 7 });
	});

	test('a running item says it is being cancelled until the engine confirms', async () => {
		await shown();
		await tell(item({ id: 7, state: 'running', done: 10 }));
		await fireEvent.click(
			await screen.findByRole('button', { name: i18n.t('queue.cancel.one', { name: 'build.tar.gz' }) })
		);

		await waitFor(() =>
			expect(within(row('build.tar.gz')).getByText(i18n.t('queue.state.cancelling'))).toBeTruthy()
		);

		await tell(item({ id: 7, state: 'cancelled', done: 10 }));
		await waitFor(() =>
			expect(within(row('build.tar.gz')).getByText(i18n.t('queue.state.cancelled'))).toBeTruthy()
		);
	});

	test('a finished item has nothing to cancel', async () => {
		await shown();

		await tell(item({ state: 'done', done: 4096 }));

		await waitFor(() => expect(row('build.tar.gz')).toBeTruthy());
		expect(
			screen.queryByRole('button', { name: i18n.t('queue.cancel.one', { name: 'build.tar.gz' }) })
		).toBeNull();
	});

	test('everything at once', async () => {
		await shown();
		await tell(item({ state: 'running' }));
		await tell(item({ id: 2, name: 'next.log' }));

		await fireEvent.click(await screen.findByRole('button', { name: i18n.t('queue.cancelAll') }));

		expect(invoke).toHaveBeenCalledWith('transfer_cancel_all');
	});

	test('"cancel all" is not offered when nothing is left to cancel', async () => {
		await shown();

		await tell(item({ state: 'done', done: 4096 }));

		await waitFor(() => expect(row('build.tar.gz')).toBeTruthy());
		expect(screen.queryByRole('button', { name: i18n.t('queue.cancelAll') })).toBeNull();
	});

	test('a cancel the engine could not take is shown, not swallowed', async () => {
		await shown();
		await tell(item({ id: 7, state: 'running' }));
		invoke.mockImplementation((cmd: string) =>
			cmd === 'transfer_cancel' ? Promise.reject('no such command') : Promise.resolve(undefined)
		);

		await fireEvent.click(
			await screen.findByRole('button', { name: i18n.t('queue.cancel.one', { name: 'build.tar.gz' }) })
		);

		expect((await screen.findByRole('alert')).textContent).toContain('no such command');
		// 取り消せなかったのだから、「取り消しています」のままにしない。
		expect(within(row('build.tar.gz')).getByText(i18n.t('queue.state.running'))).toBeTruthy();
	});
});

describe('終わった行を片付ける', () => {
	test('keeps what is still to go', async () => {
		listed = [item({ state: 'done', done: 4096 }), item({ id: 2, name: 'next.log' })];
		await shown();
		await waitFor(() => expect(row('next.log')).toBeTruthy());

		await fireEvent.click(screen.getByRole('button', { name: i18n.t('queue.clear') }));

		await waitFor(() => expect(screen.queryByText('build.tar.gz')).toBeNull());
		expect(row('next.log')).toBeTruthy();
		expect(invoke).toHaveBeenCalledWith('transfer_clear_finished');
	});

	test('is not offered while nothing has finished', async () => {
		await shown();

		await tell(item());

		await waitFor(() => expect(row('build.tar.gz')).toBeTruthy());
		expect(screen.queryByRole('button', { name: i18n.t('queue.clear') })).toBeNull();
	});
});

describe('終わったことを、置いている面へ伝える', () => {
	test('tells once, when an item reaches its end', async () => {
		const onsettled = vi.fn();
		await shown({ onsettled });
		await tell(item({ state: 'running', done: 10 }));
		expect(onsettled).not.toHaveBeenCalled();

		await tell(item({ state: 'done', done: 4096 }));
		// 同じ知らせが重ねて届いても、2 回は伝えない。
		await tell(item({ state: 'done', done: 4096 }));

		expect(onsettled).toHaveBeenCalledTimes(1);
		expect(onsettled.mock.calls[0][0]).toMatchObject({ id: 1, state: 'done' });
	});

	test('does not tell about what had finished before the screen opened', async () => {
		listed = [item({ state: 'done', done: 4096 })];
		const onsettled = vi.fn();

		await shown({ onsettled });

		await waitFor(() => expect(row('build.tar.gz')).toBeTruthy());
		expect(onsettled).not.toHaveBeenCalled();
	});
});

describe('残りの件数', () => {
	test('counts what is waiting or moving', async () => {
		listed = [
			item({ state: 'done', done: 4096 }),
			item({ id: 2, name: 'b', state: 'running' }),
			item({ id: 3, name: 'c' })
		];

		await shown();

		await waitFor(() => expect(screen.getByText(i18n.t('queue.left', { count: 2 }))).toBeTruthy());
	});
});
