// @vitest-environment jsdom
/**
 * **場所の欄に打っただけでは、操作の宛先は動かない。**
 *
 * サーバー側の場所の欄は、そのまま「いま見ている階層」として使われていました。
 * 欄に別の場所を打って Enter を押す前に［消す］を押すと、
 * **一覧に出ていないフォルダの、同じ名前のファイルが消えます**
 * （名前を変える・権限を変える・落とすも同じ）。
 *
 * 欄は下書きです。**読み直しが通ったときだけ**、その場所が「いま見ている階層」になります。
 * あわせて ——
 *
 * - 変換を確定する Enter では、移動もフォルダ作成もしない
 * - 遅れて届いた古い一覧で、新しい一覧を上書きしない
 * - 接続を切り替えたら、戻る／進むの道のりを持ち越さない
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

type Entry = { name: string; isDir: boolean; size: number };

/** 場所ごとに別の中身（**接続先も中身も架空**）。 */
const REMOTE: Record<string, Entry[]> = {
	'.': [
		{ name: 'app', isDir: true, size: 0 },
		{ name: 'notes.txt', isDir: false, size: 7 }
	],
	app: [{ name: 'inner.txt', isDir: false, size: 3 }],
	'/other': [{ name: 'other.txt', isDir: false, size: 5 }]
};

type Call = { cmd: string; args: Record<string, unknown> };
let calls: Call[] = [];
/** 場所ごとに、返事を差し替える（遅らせる・失敗させる）。 */
let overrides: Record<string, () => Promise<Entry[]>> = {};

function sent(cmd: string): Array<Record<string, unknown>> {
	return calls.filter((call) => call.cmd === cmd).map((call) => call.args);
}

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
	calls = [];
	overrides = {};
	invoke.mockReset();
	invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
		calls.push({ cmd, args: args ?? {} });
		if (cmd === 'connections_list') return Promise.resolve([]);
		if (cmd === 'session_status') {
			return Promise.resolve({ open: session.all, active: session.activeId });
		}
		if (cmd === 'local_list_dir') {
			return Promise.resolve({ path: '/home/me', parent: '/home', entries: [] });
		}
		if (cmd === 'remote_list_dir') {
			const path = String(args?.path);
			return overrides[path]?.() ?? Promise.resolve(REMOTE[path] ?? []);
		}
		if (cmd === 'remote_download') return Promise.resolve([]);
		return Promise.resolve(undefined);
	});
	session.all = [connection('test-a'), connection('test-b')];
	session.activeId = 'test-a';
});

afterEach(() => {
	cleanup();
	session.all = [];
	session.activeId = null;
});

/** サーバー側の場所の欄。 */
function pathField(): HTMLInputElement {
	return screen.getByRole('textbox', { name: i18n.t('files.remote') }) as HTMLInputElement;
}

/** サーバー側の、その札の釦。**手元側にも同じ札が在る**ので、後ろの方を取る。 */
function remoteButton(label: string): HTMLButtonElement {
	const all = screen.getAllByLabelText(label);
	return all[all.length - 1] as HTMLButtonElement;
}

function deferred<T>() {
	let resolve!: (value: T) => void;
	let reject!: (reason: unknown) => void;
	const promise = new Promise<T>((done, fail) => {
		resolve = done;
		reject = fail;
	});
	return { promise, resolve, reject };
}

async function shown() {
	render(FileBrowser);
	await screen.findByRole('button', { name: 'notes.txt' });
}

describe('場所の欄は下書き', () => {
	test('typing a path without Enter does not retarget delete', async () => {
		// Arrange —— 一覧に出ている notes.txt を選び、欄に別の場所を打つ（Enter は押さない）。
		await shown();
		await fireEvent.click(screen.getByRole('button', { name: 'notes.txt' }));
		await fireEvent.input(pathField(), { target: { value: '/other' } });

		// Act
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));
		const ask = screen.getByRole('alert').textContent ?? '';
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete.yes') }));

		// Assert —— **消えるのは、一覧に出ている階層のもの。**
		expect(ask).toContain('./notes.txt');
		expect(ask).not.toContain('/other');
		await waitFor(() => expect(sent('remote_file_remove')).toHaveLength(1));
		expect(sent('remote_file_remove')[0]).toEqual({ connection: 'test-a', path: './notes.txt' });
	});

	test('typing a path without Enter does not retarget download', async () => {
		await shown();
		await fireEvent.click(screen.getByRole('button', { name: 'notes.txt' }));
		await fireEvent.input(pathField(), { target: { value: '/other' } });

		await fireEvent.click(
			screen.getByRole('button', { name: i18n.t('files.download', { count: '1' }) })
		);

		await waitFor(() => expect(sent('remote_download')).toHaveLength(1));
		expect(sent('remote_download')[0].remoteDir).toBe('.');
	});

	test('Enter reads the typed place, and from then on that is the place', async () => {
		await shown();
		await fireEvent.input(pathField(), { target: { value: '/other' } });
		await fireEvent.keyDown(pathField(), { key: 'Enter' });

		await fireEvent.click(await screen.findByRole('button', { name: 'other.txt' }));
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));

		expect(screen.getByRole('alert').textContent).toContain('/other/other.txt');
		expect(pathField().value).toBe('/other');
	});

	test('the field follows navigation', async () => {
		await shown();
		await fireEvent.click(screen.getByRole('button', { name: 'app' }));
		await screen.findByRole('button', { name: 'inner.txt' });

		expect(pathField().value).toBe('app');
	});

	test('a place that cannot be read keeps what was typed, and sends nothing there', async () => {
		overrides['/nope'] = () => Promise.reject('No such file');
		await shown();
		await fireEvent.input(pathField(), { target: { value: '/nope' } });
		await fireEvent.keyDown(pathField(), { key: 'Enter' });

		await screen.findByText('No such file');
		// **打ったものは残す**（直して打ち直せるように）。
		expect(pathField().value).toBe('/nope');
		// 読めなかった所へは、フォルダも作らない。
		const name = screen.getByRole('textbox', { name: i18n.t('files.newdir') });
		await fireEvent.input(name, { target: { value: 'fresh' } });
		await fireEvent.keyDown(name, { key: 'Enter' });
		expect(sent('remote_ensure_dir')).toHaveLength(0);
	});
});

describe('変換を確定する Enter', () => {
	test('does not move to the half-typed place', async () => {
		await shown();
		await fireEvent.input(pathField(), { target: { value: '/other' } });

		await fireEvent.keyDown(pathField(), { key: 'Enter', isComposing: true });
		await fireEvent.keyDown(pathField(), { key: 'Enter', keyCode: 229 });

		expect(sent('remote_list_dir').map((args) => args.path)).not.toContain('/other');
	});

	test('does not make a folder with the half-typed name', async () => {
		await shown();
		const name = screen.getByRole('textbox', { name: i18n.t('files.newdir') });
		await fireEvent.input(name, { target: { value: '資料' } });

		await fireEvent.keyDown(name, { key: 'Enter', isComposing: true });
		await fireEvent.keyDown(name, { key: 'Enter', keyCode: 229 });
		expect(sent('remote_ensure_dir')).toHaveLength(0);

		// 確定したあとの Enter では作る。
		await fireEvent.keyDown(name, { key: 'Enter' });
		await waitFor(() => expect(sent('remote_ensure_dir')).toHaveLength(1));
	});
});

describe('遅れて届いた古い一覧', () => {
	test('does not replace the newer listing', async () => {
		// Arrange —— /slow を読みに行ったまま、/other を読む。
		const slow = deferred<Entry[]>();
		overrides['/slow'] = () => slow.promise;
		await shown();
		await fireEvent.input(pathField(), { target: { value: '/slow' } });
		await fireEvent.keyDown(pathField(), { key: 'Enter' });
		await fireEvent.input(pathField(), { target: { value: '/other' } });
		await fireEvent.keyDown(pathField(), { key: 'Enter' });
		await screen.findByRole('button', { name: 'other.txt' });

		// Act —— /slow の返事が、いまごろ届く。
		slow.resolve([{ name: 'slow.txt', isDir: false, size: 1 }]);
		await slow.promise;
		await Promise.resolve();
		await Promise.resolve();

		// Assert —— **画面は /other のまま。**混ざると、/other だと思って /slow のものを消す。
		expect(screen.queryByRole('button', { name: 'slow.txt' })).toBeNull();
		expect(screen.getByRole('button', { name: 'other.txt' })).toBeTruthy();
		expect(pathField().value).toBe('/other');
		await fireEvent.click(screen.getByRole('button', { name: 'other.txt' }));
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));
		expect(screen.getByRole('alert').textContent).toContain('/other/other.txt');
	});

	test('a late failure does not wipe the newer listing', async () => {
		const slow = deferred<Entry[]>();
		overrides['/slow'] = () => slow.promise;
		await shown();
		await fireEvent.input(pathField(), { target: { value: '/slow' } });
		await fireEvent.keyDown(pathField(), { key: 'Enter' });
		await fireEvent.input(pathField(), { target: { value: '/other' } });
		await fireEvent.keyDown(pathField(), { key: 'Enter' });
		await screen.findByRole('button', { name: 'other.txt' });

		slow.reject('Timed out');
		await slow.promise.catch(() => undefined);
		await Promise.resolve();
		await Promise.resolve();

		expect(screen.getByRole('button', { name: 'other.txt' })).toBeTruthy();
		expect(screen.queryByText('Timed out')).toBeNull();
	});
});

describe('接続を切り替えたら、道のりは持ち越さない', () => {
	test('back is not offered on a connection that has not gone anywhere yet', async () => {
		// Arrange —— test-a で 1 つ奥へ入る（戻れる状態）。
		await shown();
		await fireEvent.click(screen.getByRole('button', { name: 'app' }));
		await screen.findByRole('button', { name: 'inner.txt' });
		expect(remoteButton(i18n.t('files.back')).disabled).toBe(false);

		// Act —— test-b のタブへ。
		await fireEvent.click(screen.getByRole('button', { name: 'test-b' }));
		await waitFor(() =>
			expect(sent('remote_list_dir').at(-1)).toEqual({ connection: 'test-b', path: '.' })
		);
		await screen.findByRole('button', { name: 'notes.txt' });

		// Assert —— **test-a の道のりで、test-b を戻らない。**
		expect(remoteButton(i18n.t('files.back')).disabled).toBe(true);
		expect(remoteButton(i18n.t('files.forward')).disabled).toBe(true);
	});
});
