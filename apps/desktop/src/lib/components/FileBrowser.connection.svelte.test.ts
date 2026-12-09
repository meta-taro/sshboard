// @vitest-environment jsdom
/**
 * **人のファイル操作は、一覧を読んだ接続を名指しして送る。**
 *
 * 画面の宛先は全体で 1 つで、**AI も動かせます**（`focus_connection`）。
 * パスだけを送ると、人が 1 台目の `/x` で［削除］を押した直前に宛先が動いたとき、
 * **同じパスが 2 台目で消えます**（人の操作なので、書き込みの囲いも掛からない）。
 *
 * だから画面は「**この一覧はどの接続で読んだか**」を覚え、操作のたびにそれを渡します。
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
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

function connection(id: string, name: string) {
	return {
		id,
		name,
		fingerprint: 'SHA256:xxxx',
		hostKeyAlgorithm: 'ssh-ed25519',
		write: { aiRoots: [], humanUnrestricted: true }
	};
}

type Call = { cmd: string; args: Record<string, unknown> };
let calls: Call[] = [];
/** 2 台目の一覧を、返さずに止めておく（宛先が動いた直後の隙間を作る）。 */
let holdSecondListing = false;

function sent(cmd: string): Array<Record<string, unknown>> {
	return calls.filter((call) => call.cmd === cmd).map((call) => call.args);
}

beforeEach(() => {
	calls = [];
	holdSecondListing = false;
	invoke.mockReset();
	invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
		calls.push({ cmd, args: args ?? {} });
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
			if (holdSecondListing && args?.connection === 'b') return new Promise(() => {});
			return Promise.resolve([{ name: 'today.log', isDir: false, size: 12 }]);
		}
		if (cmd === 'remote_download') return Promise.resolve([{ name: 'today.log', bytes: 12 }]);
		if (cmd === 'remote_upload') return Promise.resolve([{ name: 'notes.txt', bytes: 7 }]);
		return Promise.resolve(undefined);
	});
	session.all = [connection('a', '1 台目'), connection('b', '2 台目')];
	session.activeId = 'a';
});

afterEach(() => {
	cleanup();
	session.all = [];
	session.activeId = null;
});

/** 札に件数が入るボタンを、件数を抜いた決まり文句で探す。 */
function countedButton(key: 'files.download' | 'files.upload'): HTMLButtonElement {
	const label = i18n
		.t(key, { count: '\u0000' })
		.split('\u0000')
		.map((part) => part.trim())
		.reduce((longest, part) => (part.length > longest.length ? part : longest), '');
	const found = screen.getAllByRole('button').find((b) => b.textContent?.includes(label));
	if (!found) throw new Error(`ボタンが見つかりません（${label} で探した）`);
	return found as HTMLButtonElement;
}

describe('一覧を読んだ接続を名指しする', () => {
	test('reads the listing on the connection it names', async () => {
		render(FileBrowser);
		await screen.findByText('today.log');

		expect(sent('remote_list_dir')[0]).toMatchObject({ connection: 'a' });
	});

	test('downloads from the connection the listing was read on', async () => {
		render(FileBrowser);
		await fireEvent.click(await screen.findByText('today.log'));
		await waitFor(() => expect(countedButton('files.download').disabled).toBe(false));
		await fireEvent.click(countedButton('files.download'));

		await waitFor(() => expect(sent('remote_download')).toHaveLength(1));
		expect(sent('remote_download')[0]).toMatchObject({ connection: 'a' });
	});

	test('uploads to the connection the listing was read on', async () => {
		render(FileBrowser);
		await screen.findByText('today.log');
		await fireEvent.click((await screen.findAllByRole('button', { name: 'notes.txt' }))[0]);
		await waitFor(() => expect(countedButton('files.upload').disabled).toBe(false));
		await fireEvent.click(countedButton('files.upload'));

		await waitFor(() => expect(sent('remote_upload')).toHaveLength(1));
		expect(sent('remote_upload')[0]).toMatchObject({ connection: 'a' });
	});

	test('makes a directory on the connection the listing was read on', async () => {
		render(FileBrowser);
		await screen.findByText('today.log');
		const field = screen.getByPlaceholderText(i18n.t('files.newdir'));
		await fireEvent.input(field, { target: { value: 'fresh' } });
		await fireEvent.keyDown(field, { key: 'Enter' });

		await waitFor(() => expect(sent('remote_ensure_dir')).toHaveLength(1));
		expect(sent('remote_ensure_dir')[0]).toMatchObject({ connection: 'a', path: './fresh' });
	});

	test('hands the listing connection to the rename and delete actions', async () => {
		render(FileBrowser);
		await fireEvent.click(await screen.findByText('today.log'));
		await fireEvent.click(await screen.findByRole('button', { name: i18n.t('files.delete') }));
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete.yes') }));

		await waitFor(() => expect(sent('remote_file_remove')).toHaveLength(1));
		expect(sent('remote_file_remove')[0]).toMatchObject({ connection: 'a' });
	});
});

describe('宛先が動いた直後（新しい一覧がまだ無い）', () => {
	test('does not write anywhere until the new listing has arrived', async () => {
		render(FileBrowser);
		await screen.findByText('today.log');
		const field = screen.getByPlaceholderText(i18n.t('files.newdir'));
		await fireEvent.input(field, { target: { value: 'fresh' } });

		// **AI が宛先を動かした。**2 台目の一覧は、まだ返っていない。
		holdSecondListing = true;
		session.activeId = 'b';
		await waitFor(() =>
			expect(sent('remote_list_dir').some((args) => args.connection === 'b')).toBe(true)
		);

		// 人は 1 台目のつもりで押す。**どちらの台にも作らない。**
		await fireEvent.keyDown(field, { key: 'Enter' });
		await Promise.resolve();
		expect(sent('remote_ensure_dir')).toEqual([]);
	});
});
