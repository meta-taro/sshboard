// @vitest-environment jsdom
/**
 * **ファイルの面の赤い帯は、表示の言語で出る**（Issue #35）。
 *
 * 実行体の日本語の文をそのまま流していたので、英語の画面でも日本語で出ていました。
 * 実行体は符丁を返し、帯はその言語の文を出します。元の文は「詳細」の中にだけ出ます。
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invoke(...a) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => {} }));
vi.mock('@tauri-apps/api/webview', () => ({
	getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} })
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: async () => null }));

import { i18n } from '$lib/i18n/i18n.svelte';
import { session } from '$lib/session.svelte';

import FileBrowser from './FileBrowser.svelte';

/** 命令ごとに、返事を差し替える（**接続先も中身も架空**）。 */
let answers: Record<string, (args: Record<string, unknown>) => Promise<unknown>> = {};

function connection(id: string) {
	return {
		id,
		name: id,
		fingerprint: 'SHA256:xxxx',
		hostKeyAlgorithm: 'ssh-ed25519',
		write: { aiRoots: [], humanUnrestricted: true }
	};
}

beforeEach(() => {
	answers = {};
	invoke.mockReset();
	invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
		const answer = answers[cmd];
		if (answer) return answer(args ?? {});
		if (cmd === 'connections_list') return Promise.resolve([]);
		if (cmd === 'session_status') {
			return Promise.resolve({ open: session.all, active: session.activeId });
		}
		if (cmd === 'local_list_dir') {
			return Promise.resolve({ path: '/home/me', parent: '/home', entries: [] });
		}
		if (cmd === 'remote_list_dir') {
			return Promise.resolve([{ name: 'notes.txt', isDir: false, size: 7 }]);
		}
		return Promise.resolve(undefined);
	});
	session.all = [connection('test-a')];
	session.activeId = 'test-a';
});

afterEach(() => {
	cleanup();
	session.all = [];
	session.activeId = null;
});

function pathField(): HTMLInputElement {
	return screen.getByRole('textbox', { name: i18n.t('files.remote') }) as HTMLInputElement;
}

async function shown() {
	render(FileBrowser);
	await screen.findByRole('button', { name: 'notes.txt' });
}

async function goTo(path: string) {
	await fireEvent.input(pathField(), { target: { value: path } });
	await fireEvent.keyDown(pathField(), { key: 'Enter' });
}

describe('一覧を読めなかったとき', () => {
	test('says why in the language of the screen, not in the backend wording', async () => {
		await shown();
		answers.remote_list_dir = () => Promise.reject({ code: 'noSuchPath', path: '/gone' });

		await goTo('/gone');

		const band = await screen.findByRole('alert');
		expect(band.textContent).toContain(i18n.t('fail.noSuchPath', { path: '/gone' }));
		expect(band.textContent).not.toContain('[object Object]');
		// **詳細が無ければ、開く所も出さない。**
		expect(within(band).queryByText(i18n.t('fail.details'))).toBeNull();
	});

	test('keeps the raw reason inside a collapsed “details”, out of the sentence', async () => {
		const raw = '**呼び直して確かめないでください** —— `await_answer` で待ってください';
		await shown();
		answers.remote_list_dir = () => Promise.reject({ code: 'other', detail: raw });

		await goTo('/gone');

		const band = await screen.findByRole('alert');
		const details = band.querySelector('details');
		expect(details).not.toBeNull();
		// **畳んで出す。**開くまでは、短い文だけが見える。
		expect(details?.open).toBe(false);
		expect(details?.querySelector('summary')?.textContent).toBe(i18n.t('fail.details'));
		expect(details?.textContent).toContain(raw);
		expect(band.querySelector('.sentence')?.textContent).toBe(i18n.t('fail.other'));
	});

	test('a plain string from an older path still shows as it is', async () => {
		await shown();
		answers.remote_list_dir = () => Promise.reject('Timed out');

		await goTo('/slow');

		expect((await screen.findByRole('alert')).textContent).toContain('Timed out');
	});
});

describe('上げる・落とす・作るが断られたとき', () => {
	test('a refused download names the file it stopped on', async () => {
		await shown();
		answers.remote_download = () => Promise.reject({ code: 'localExists', item: 'notes.txt' });
		await fireEvent.click(screen.getByRole('button', { name: 'notes.txt' }));

		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.download', { count: '1' }) }));

		await waitFor(() =>
			expect(screen.getByRole('alert').textContent).toContain(
				i18n.t('fail.localExists', { item: 'notes.txt' })
			)
		);
	});

	test('a refused action on one file shows the localized sentence in the band', async () => {
		await shown();
		answers.remote_file_remove = () =>
			Promise.reject({ code: 'permissionDenied', path: '/srv/app/notes.txt' });
		await fireEvent.click(screen.getByRole('button', { name: 'notes.txt' }));
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));

		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete.yes') }));

		const wanted = i18n.t('fail.permissionDenied', { path: '/srv/app/notes.txt' });
		await waitFor(() =>
			expect(
				screen.getAllByRole('alert').some((band) => band.textContent?.includes(wanted))
			).toBe(true)
		);
	});

	test('a failure while reading this computer is localized too', async () => {
		answers.local_list_dir = () =>
			Promise.reject({ code: 'localUnreadable', path: '/home/me', detail: 'denied' });

		render(FileBrowser);

		const band = await screen.findByRole('alert');
		expect(band.querySelector('.sentence')?.textContent).toBe(
			i18n.t('fail.localUnreadable', { path: '/home/me' })
		);
		expect(band.querySelector('details')?.textContent).toContain('denied');
	});
});
