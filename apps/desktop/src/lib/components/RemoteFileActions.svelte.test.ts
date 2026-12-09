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
