// @vitest-environment jsdom
/**
 * **ファイルの面と、転送の列のつなぎ。**
 *
 * 上げる・落とすを押すと、列に並べて**すぐ手が空きます**（終わるまで面を止めない）。
 * 終わったことは列の知らせで分かるので、そのときに一覧を読み直します ——
 * **その場所へ上げる分が全部終わってから 1 回だけ**（1 件ごとに読み直すと、
 * 選びかけのものがそのたびに外れます）。
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invoke(...a) }));
const handlers: Record<string, (event: { payload: unknown }) => void> = {};
vi.mock('@tauri-apps/api/event', () => ({
	listen: async (name: string, handler: (event: { payload: unknown }) => void) => {
		handlers[name] = handler;
		return () => {
			delete handlers[name];
		};
	}
}));
vi.mock('@tauri-apps/api/webview', () => ({
	getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} })
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: async () => null }));

import { i18n } from '$lib/i18n/i18n.svelte';
import { session } from '$lib/session.svelte';
import { QUEUE_EVENT, type QueueItem } from '$lib/transfer-queue';

import FileBrowser from './FileBrowser.svelte';

function queued(over: Partial<QueueItem> = {}): QueueItem {
	return {
		id: 1,
		connection: 'a',
		direction: 'up',
		name: 'notes.txt',
		remoteDir: '.',
		state: 'waiting',
		done: 0,
		total: 7,
		failure: null,
		...over
	};
}

/** 上げる・落とすの返事を、試験が出すまで保留にできるようにする。 */
let pendingUpload: Promise<unknown> | null = null;

beforeEach(() => {
	pendingUpload = null;
	invoke.mockReset();
	invoke.mockImplementation((cmd: string) => {
		if (cmd === 'connections_list') return Promise.resolve([]);
		if (cmd === 'session_status') {
			return Promise.resolve({ open: session.all, active: session.activeId });
		}
		if (cmd === 'local_list_dir') {
			return Promise.resolve({
				path: '/home/me',
				parent: '/home',
				entries: [{ name: 'notes.txt', isDir: false, size: 7 }]
			});
		}
		if (cmd === 'remote_list_dir') {
			return Promise.resolve([{ name: 'today.log', isDir: false, size: 12, aiWritable: false }]);
		}
		if (cmd === 'remote_upload') return pendingUpload ?? Promise.resolve([queued()]);
		if (cmd === 'remote_download') {
			return Promise.resolve([queued({ id: 2, direction: 'down', name: 'today.log' })]);
		}
		if (cmd === 'transfer_queue_list') return Promise.resolve([]);
		return Promise.resolve(undefined);
	});
	session.all = [
		{
			id: 'a',
			name: '1 台目',
			fingerprint: 'SHA256:xxxx',
			hostKeyAlgorithm: 'ssh-ed25519',
			write: { aiRoots: [], humanUnrestricted: true }
		}
	];
	session.activeId = 'a';
});

afterEach(() => {
	cleanup();
	session.all = [];
	session.activeId = null;
});

function sent(cmd: string): unknown[] {
	return invoke.mock.calls.filter((call) => call[0] === cmd);
}

function button(key: 'files.upload' | 'files.download', count: number): HTMLButtonElement {
	return screen.getByRole('button', {
		name: i18n.t(key, { count: String(count) })
	}) as HTMLButtonElement;
}

async function shown() {
	render(FileBrowser);
	await screen.findByText('today.log');
	await waitFor(() => expect(handlers[QUEUE_EVENT]).toBeDefined());
}

async function tell(item: QueueItem) {
	handlers[QUEUE_EVENT]({ payload: item });
	await Promise.resolve();
}

async function stageAndUpload() {
	await fireEvent.click(screen.getAllByRole('button', { name: 'notes.txt' })[0]);
	await waitFor(() => expect(button('files.upload', 1).disabled).toBe(false));
	await fireEvent.click(button('files.upload', 1));
	await waitFor(() => expect(sent('remote_upload')).toHaveLength(1));
}

describe('上げるを押したら、並べてすぐ手が空く', () => {
	test('the staged files leave the waiting list as soon as they are queued', async () => {
		await shown();

		await stageAndUpload();

		// 転送はまだ 1 バイトも動いていない。それでも上げ待ちは空になっている。
		await waitFor(() => expect(button('files.upload', 0).disabled).toBe(true));
	});

	test('the queue shows what the engine announces', async () => {
		await shown();
		await stageAndUpload();

		await tell(queued({ state: 'running', done: 3 }));

		const panel = await screen.findByRole('region', { name: i18n.t('queue.label') });
		expect(panel.textContent).toContain('notes.txt');
		expect(panel.textContent).toContain(i18n.t('queue.state.running'));
	});

	test('the listing is not re-read just because something was queued', async () => {
		await shown();
		const before = sent('remote_list_dir').length;

		await stageAndUpload();
		await tell(queued({ state: 'running', done: 3 }));

		expect(sent('remote_list_dir')).toHaveLength(before);
	});

	test('a refusal to queue is shown in the band and nothing is cleared', async () => {
		pendingUpload = Promise.reject({ code: 'noFileName', path: '/' });
		await shown();

		await stageAndUpload();

		expect((await screen.findByRole('alert')).textContent).toContain(
			i18n.t('fail.noFileName', { path: '/' })
		);
		expect(button('files.upload', 1).disabled).toBe(false);
	});
});

describe('終わったら、一覧を読み直す', () => {
	test('re-reads the server side when an upload to the shown folder finishes', async () => {
		await shown();
		await stageAndUpload();
		const before = sent('remote_list_dir').length;

		await tell(queued({ state: 'done', done: 7 }));

		await waitFor(() => expect(sent('remote_list_dir')).toHaveLength(before + 1));
	});

	test('waits until the last upload to that folder has finished', async () => {
		await shown();
		await stageAndUpload();
		await tell(queued({ id: 1, state: 'running' }));
		await tell(queued({ id: 2, name: 'second.txt' }));
		const before = sent('remote_list_dir').length;

		await tell(queued({ id: 1, state: 'done', done: 7 }));
		expect(sent('remote_list_dir')).toHaveLength(before);

		await tell(queued({ id: 2, name: 'second.txt', state: 'done', done: 7 }));
		await waitFor(() => expect(sent('remote_list_dir')).toHaveLength(before + 1));
	});

	test('does not re-read for an upload that went to another folder or another connection', async () => {
		await shown();
		const before = sent('remote_list_dir').length;

		await tell(queued({ id: 5, remoteDir: '/elsewhere', state: 'done', done: 7 }));
		await tell(queued({ id: 6, connection: 'b', state: 'done', done: 7 }));

		expect(sent('remote_list_dir')).toHaveLength(before);
	});

	test('does not re-read for an upload that was cancelled or failed', async () => {
		await shown();
		const before = sent('remote_list_dir').length;

		await tell(queued({ id: 5, state: 'cancelled' }));
		await tell(queued({ id: 6, state: 'failed', failure: { code: 'permissionDenied' } }));

		expect(sent('remote_list_dir')).toHaveLength(before);
	});

	test('re-reads this computer when a download finishes', async () => {
		await shown();
		await fireEvent.click(screen.getByRole('button', { name: 'today.log' }));
		await waitFor(() => expect(button('files.download', 1).disabled).toBe(false));
		await fireEvent.click(button('files.download', 1));
		await waitFor(() => expect(sent('remote_download')).toHaveLength(1));
		const before = sent('local_list_dir').length;

		await tell(queued({ id: 2, direction: 'down', name: 'today.log', state: 'done', done: 12 }));

		await waitFor(() => expect(sent('local_list_dir')).toHaveLength(before + 1));
	});
});

describe('上書きの許しは 1 回きり', () => {
	test('the box is cleared once the download has been queued', async () => {
		await shown();
		await fireEvent.click(screen.getByRole('button', { name: 'today.log' }));
		const box = (await screen.findByLabelText(i18n.t('files.overwrite'))) as HTMLInputElement;
		await fireEvent.click(box);
		await fireEvent.click(button('files.download', 1));
		await waitFor(() => expect(sent('remote_download')).toHaveLength(1));
		expect(sent('remote_download')[0]).toMatchObject(['remote_download', { overwrite: true }]);

		// もう一度選ぶと、箱は外れた状態で出てくる。
		await fireEvent.click(await screen.findByRole('button', { name: 'today.log' }));
		const again = (await screen.findByLabelText(i18n.t('files.overwrite'))) as HTMLInputElement;
		expect(again.checked).toBe(false);
	});
});
