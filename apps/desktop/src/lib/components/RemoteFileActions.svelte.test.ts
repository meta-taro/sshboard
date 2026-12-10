// @vitest-environment jsdom
/**
 * **人の画面から、サーバーのファイル 1 つの名前を変える・消す**（Phase 2・2026-12-08）。
 *
 * 上げる・落とす・作るはあったのに、消す・名前を変えるが無く、
 * 普通の SFTP クライアントでできることに端末が要りました。
 *
 * - **消すのは、もう一度押してから**（破壊的な操作は実行前に人へ確かめる。戻せない）
 * - **打つのは名前だけ**（`/` を通さない・今見ている階層の中だけ）
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invoke(...a) }));

import { i18n } from '$lib/i18n/i18n.svelte';

import RemoteFileActions from './RemoteFileActions.svelte';

let done: string[] = [];
let failed: string[] = [];

/** 一覧を読んだ接続。**操作はここへ名指しで届く**（画面の宛先が動いても付いて行かない）。 */
const LISTED_ON = 'srv-a';

function show(name = 'app.conf', dir = '/srv/app', connection: string | null = LISTED_ON) {
	return render(RemoteFileActions, {
		connection,
		dir,
		name,
		disabled: false,
		ondone: (message: string) => done.push(message),
		onfail: (error: string) => failed.push(error)
	});
}

beforeEach(() => {
	done = [];
	failed = [];
	invoke.mockReset();
	invoke.mockResolvedValue(undefined);
});

afterEach(cleanup);

describe('消す', () => {
	test('asks once more and removes only after the second press', async () => {
		show();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));

		// **1 回目では何も消さない。**
		expect(invoke).not.toHaveBeenCalled();
		expect(screen.getByRole('alert').textContent).toContain('app.conf');

		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete.yes') }));
		await waitFor(() =>
			expect(invoke).toHaveBeenCalledWith('remote_file_remove', {
				connection: LISTED_ON,
				path: '/srv/app/app.conf'
			})
		);
		expect(done).toHaveLength(1);
	});

	test('cancelling leaves the file alone', async () => {
		show();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.cancel') }));

		expect(invoke).not.toHaveBeenCalled();
		expect(screen.queryByRole('alert')).toBeNull();
	});

	test('a pending confirmation does not carry over to another file', async () => {
		const view = show('a.conf');
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));
		await view.rerender({ name: 'b.conf' });

		// **選び直したら、確かめ直す。**残すと、見ていないファイルを 1 回で消す。
		expect(screen.queryByRole('button', { name: i18n.t('files.delete.yes') })).toBeNull();
	});

	test('reports the failure instead of claiming success', async () => {
		invoke.mockRejectedValue('Permission denied');
		show();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete.yes') }));

		await waitFor(() => expect(failed).toEqual(['Permission denied']));
		expect(done).toHaveLength(0);
	});
});

describe('断られた理由は、表示の言語で伝える（Issue #35）', () => {
	test('a structured refusal reaches the screen as a localized sentence', async () => {
		// 実行体は文ではなく符丁を返す。**日本語の文をそのまま帯へ流さない。**
		invoke.mockRejectedValue({ code: 'permissionDenied', path: '/srv/app/app.conf' });
		show();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete.yes') }));

		await waitFor(() =>
			expect(failed).toEqual([i18n.t('fail.permissionDenied', { path: '/srv/app/app.conf' })])
		);
		expect(done).toHaveLength(0);
	});

	test('renaming onto an existing name says so, and passes the details along', async () => {
		invoke.mockRejectedValue({ code: 'alreadyExists', path: '/srv/app/b.conf' });
		const details: Array<string | null | undefined> = [];
		render(RemoteFileActions, {
			connection: LISTED_ON,
			dir: '/srv/app',
			name: 'app.conf',
			disabled: false,
			ondone: (message: string) => done.push(message),
			onfail: (error: string, detail?: string | null) => {
				failed.push(error);
				details.push(detail);
			}
		});
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.rename') }));
		const field = screen.getByRole('textbox', { name: i18n.t('files.rename.to') });
		await fireEvent.input(field, { target: { value: 'b.conf' } });
		await fireEvent.keyDown(field, { key: 'Enter' });

		await waitFor(() =>
			expect(failed).toEqual([i18n.t('fail.alreadyExists', { path: '/srv/app/b.conf' })])
		);
		expect(details).toEqual([null]);
	});

	test('a reason without a code keeps its raw text as details', async () => {
		invoke.mockRejectedValue({ code: 'serverFailed', detail: 'サーバーの言い分' });
		const details: Array<string | null | undefined> = [];
		render(RemoteFileActions, {
			connection: LISTED_ON,
			dir: '/srv/app',
			name: 'app.conf',
			disabled: false,
			ondone: () => {},
			onfail: (error: string, detail?: string | null) => {
				failed.push(error);
				details.push(detail);
			}
		});
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete.yes') }));

		await waitFor(() => expect(failed).toEqual([i18n.t('fail.serverFailed')]));
		expect(details).toEqual(['サーバーの言い分']);
	});
});

describe('名前を変える', () => {
	test('renames inside the directory on screen', async () => {
		show();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.rename') }));
		const field = screen.getByRole('textbox', { name: i18n.t('files.rename.to') });
		await fireEvent.input(field, { target: { value: 'app.conf.bak' } });
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.rename.yes') }));

		await waitFor(() =>
			expect(invoke).toHaveBeenCalledWith('remote_file_rename', {
				connection: LISTED_ON,
				from: '/srv/app/app.conf',
				to: '/srv/app/app.conf.bak'
			})
		);
		expect(done).toHaveLength(1);
	});

	test('will not send a name with a slash', async () => {
		show();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.rename') }));
		const field = screen.getByRole('textbox', { name: i18n.t('files.rename.to') });
		await fireEvent.input(field, { target: { value: '../elsewhere.conf' } });

		const go = screen.getByRole('button', { name: i18n.t('files.rename.yes') }) as HTMLButtonElement;
		expect(go.disabled).toBe(true);
		await fireEvent.keyDown(field, { key: 'Enter' });
		expect(invoke).not.toHaveBeenCalled();
		expect(screen.getByText(i18n.t('files.rename.slash'))).toBeTruthy();
	});
});

describe('権限を変える', () => {
	test('starts from the current mode and sends the typed one', async () => {
		invoke.mockImplementation((cmd: string) =>
			Promise.resolve(cmd === 'remote_file_mode' ? '0644' : undefined)
		);
		show('run.sh');
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.chmod') }));
		const field = (await screen.findByDisplayValue('0644')) as HTMLInputElement;
		expect(invoke).toHaveBeenCalledWith('remote_file_mode', {
			connection: LISTED_ON,
			path: '/srv/app/run.sh'
		});

		await fireEvent.input(field, { target: { value: '0750' } });
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.chmod.yes') }));

		await waitFor(() =>
			expect(invoke).toHaveBeenCalledWith('remote_file_chmod', {
				connection: LISTED_ON,
				path: '/srv/app/run.sh',
				mode: '0750'
			})
		);
		expect(done).toHaveLength(1);
	});

	test('will not send something that is not 3 or 4 octal digits', async () => {
		invoke.mockImplementation((cmd: string) =>
			Promise.resolve(cmd === 'remote_file_mode' ? '0644' : undefined)
		);
		show('run.sh');
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.chmod') }));
		const field = await screen.findByDisplayValue('0644');
		await fireEvent.input(field, { target: { value: 'u+x' } });

		const go = screen.getByRole('button', { name: i18n.t('files.chmod.yes') }) as HTMLButtonElement;
		expect(go.disabled).toBe(true);
		expect(screen.getByText(i18n.t('files.chmod.bad'))).toBeTruthy();
		expect(invoke).not.toHaveBeenCalledWith('remote_file_chmod', expect.anything());
	});
});

describe('どの接続の一覧かが分からないときは、何も送らない', () => {
	// **画面の宛先は AI も動かせる。**名指しできないまま送ると、
	// 同じパスが、人の見ていない別の台で消える。
	test('does not remove when the listing has no connection', async () => {
		show('app.conf', '/srv/app', null);
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete.yes') }));

		await Promise.resolve();
		expect(invoke).not.toHaveBeenCalled();
		expect(done).toHaveLength(0);
	});
});

describe('消す前の確かめに、どのフォルダのものかを出す', () => {
	// **名前だけでは、どこのファイルかが分からない。**同じ名前は別のフォルダにも在る。
	test('shows the folder together with the name', async () => {
		show('app.conf', '/srv/app');
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));

		expect(screen.getByRole('alert').textContent).toContain('/srv/app/app.conf');
	});
});

describe('キーボードだけで使える', () => {
	test('entering rename puts the keyboard in the field with the name selected', async () => {
		show('app.conf');
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.rename') }));

		const field = screen.getByRole('textbox', { name: i18n.t('files.rename.to') }) as HTMLInputElement;
		await waitFor(() => expect(document.activeElement).toBe(field));
		expect(field.selectionStart).toBe(0);
		expect(field.selectionEnd).toBe('app.conf'.length);
	});

	test('entering chmod puts the keyboard in the field, and selects the mode once it arrives', async () => {
		invoke.mockImplementation((cmd: string) =>
			Promise.resolve(cmd === 'remote_file_mode' ? '0644' : undefined)
		);
		show('run.sh');
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.chmod') }));

		const field = (await screen.findByDisplayValue('0644')) as HTMLInputElement;
		await waitFor(() => expect(document.activeElement).toBe(field));
		await waitFor(() => expect(field.selectionEnd).toBe(4));
		expect(field.selectionStart).toBe(0);
	});

	test('the delete confirmation starts on the safe button', async () => {
		show();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));

		// **開いた勢いの Enter で消えない。**
		await waitFor(() =>
			expect(document.activeElement).toBe(screen.getByRole('button', { name: i18n.t('files.cancel') }))
		);
	});

	test('Escape leaves rename and returns to the button that opened it', async () => {
		show();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.rename') }));
		const field = screen.getByRole('textbox', { name: i18n.t('files.rename.to') });
		await fireEvent.keyDown(field, { key: 'Escape' });

		const opener = await screen.findByRole('button', { name: i18n.t('files.rename') });
		await waitFor(() => expect(document.activeElement).toBe(opener));
		expect(invoke).not.toHaveBeenCalled();
	});

	test('Escape leaves chmod and returns to the button that opened it', async () => {
		show();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.chmod') }));
		const field = screen.getByRole('textbox', { name: i18n.t('files.chmod.to') });
		await fireEvent.keyDown(field, { key: 'Escape' });

		const opener = await screen.findByRole('button', { name: i18n.t('files.chmod') });
		await waitFor(() => expect(document.activeElement).toBe(opener));
	});

	test('Escape leaves the delete confirmation without deleting', async () => {
		show();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.delete') }));
		const cancel = screen.getByRole('button', { name: i18n.t('files.cancel') });
		await fireEvent.keyDown(cancel, { key: 'Escape' });

		const opener = await screen.findByRole('button', { name: i18n.t('files.delete') });
		await waitFor(() => expect(document.activeElement).toBe(opener));
		expect(screen.queryByRole('alert')).toBeNull();
		expect(invoke).not.toHaveBeenCalled();
	});
});

describe('変換を確定する Enter では送らない', () => {
	// **日本語などの入力では、Enter は「変換の確定」。**そこで送ると、打ちかけの名前で変わる。
	test('a composing Enter does not rename', async () => {
		show();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.rename') }));
		const field = screen.getByRole('textbox', { name: i18n.t('files.rename.to') });
		await fireEvent.input(field, { target: { value: '設定.conf' } });

		await fireEvent.keyDown(field, { key: 'Enter', isComposing: true });
		// WebKit は確定の Enter を `isComposing: false`・`keyCode: 229` で出す。
		await fireEvent.keyDown(field, { key: 'Enter', keyCode: 229 });
		expect(invoke).not.toHaveBeenCalled();

		// 確定したあとの Enter では送る。
		await fireEvent.keyDown(field, { key: 'Enter' });
		await waitFor(() =>
			expect(invoke).toHaveBeenCalledWith('remote_file_rename', expect.anything())
		);
	});

	test('a composing Enter does not change the mode', async () => {
		invoke.mockImplementation((cmd: string) =>
			Promise.resolve(cmd === 'remote_file_mode' ? '0644' : undefined)
		);
		show('run.sh');
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.chmod') }));
		const field = await screen.findByDisplayValue('0644');

		await fireEvent.keyDown(field, { key: 'Enter', isComposing: true });
		await fireEvent.keyDown(field, { key: 'Enter', keyCode: 229 });

		expect(invoke).not.toHaveBeenCalledWith('remote_file_chmod', expect.anything());
	});
});

describe('遅れて届いた「今の権限」を、別のものへ書かない', () => {
	/** 手で解く約束。**返事の遅い実行体**を作る。 */
	function deferred<T>() {
		let resolve!: (value: T) => void;
		const promise = new Promise<T>((done) => (resolve = done));
		return { promise, resolve };
	}

	test('a late reply for another file does not land in this file’s field', async () => {
		// Arrange —— a.conf の権限を尋ねたまま、b.conf を選び直して尋ね直す。
		const slow = deferred<string>();
		invoke.mockImplementation((cmd: string, args?: { path?: string }) => {
			if (cmd !== 'remote_file_mode') return Promise.resolve(undefined);
			return args?.path === '/srv/app/a.conf' ? slow.promise : Promise.resolve('0600');
		});
		const view = show('a.conf');
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.chmod') }));
		await view.rerender({ name: 'b.conf' });
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.chmod') }));
		const field = (await screen.findByDisplayValue('0600')) as HTMLInputElement;

		// Act —— a.conf の返事が、いまごろ届く。
		slow.resolve('0777');
		await slow.promise;
		await Promise.resolve();

		// Assert —— **b.conf の欄に a.conf の権限を入れない**（そのまま押すと 0777 になる）。
		expect(field.value).toBe('0600');
	});

	test('a late reply does not overwrite what the person already typed', async () => {
		const slow = deferred<string>();
		invoke.mockImplementation((cmd: string) =>
			cmd === 'remote_file_mode' ? slow.promise : Promise.resolve(undefined)
		);
		show('run.sh');
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.chmod') }));
		const field = screen.getByRole('textbox', { name: i18n.t('files.chmod.to') }) as HTMLInputElement;
		await fireEvent.input(field, { target: { value: '0750' } });

		slow.resolve('0644');
		await slow.promise;
		await Promise.resolve();

		expect(field.value).toBe('0750');
	});

	test('a late reply after cancelling does not come back as an error for nothing', async () => {
		let fail!: (reason: string) => void;
		const slow = new Promise<string>((_, reject) => (fail = reject));
		invoke.mockImplementation((cmd: string) =>
			cmd === 'remote_file_mode' ? slow : Promise.resolve(undefined)
		);
		const view = show('a.conf');
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('files.chmod') }));
		await view.rerender({ name: 'b.conf' });

		fail('No such file');
		await slow.catch(() => undefined);
		await Promise.resolve();

		// **もう見ていないファイルの失敗を、いまのファイルの失敗として出さない。**
		expect(failed).toEqual([]);
	});
});
