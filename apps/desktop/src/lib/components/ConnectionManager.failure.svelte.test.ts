// @vitest-environment jsdom
/**
 * **接続の管理の赤い帯は、表示の言語で出る**（Issue #38）。
 *
 * 保存・一覧の読み込み・`~/.ssh/config` の読み込みが断られると、実行体の日本語の文が
 * そのまま出ていました。実行体は符丁を返し、帯はその言語の文を出します。
 * 元の文は「詳細」の中にだけ出ます。
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invoke(...a) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => {} }));

import { i18n } from '$lib/i18n/i18n.svelte';

import ConnectionManager from './ConnectionManager.svelte';

/** 命令ごとに、返事を差し替える（**接続先は架空**）。 */
let answers: Record<string, () => Promise<unknown>> = {};

beforeEach(() => {
	answers = {};
	invoke.mockReset();
	invoke.mockImplementation((cmd: string) => {
		const answer = answers[cmd];
		if (answer) return answer();
		if (cmd === 'connections_list') return Promise.resolve([]);
		if (cmd === 'connections_path') return Promise.resolve('/tmp/connections.toml');
		return Promise.resolve(undefined);
	});
	i18n.set('en');
});

afterEach(() => cleanup());

/** 失敗の帯。**入力欄の注意書きも `alert` なので、帯だけを引きます。** */
async function band(): Promise<HTMLElement> {
	return await waitFor(() => {
		const found = document.querySelector<HTMLElement>('.failure[role="alert"]');
		if (!found) throw new Error('帯がまだ出ていない');
		return found;
	});
}

describe('接続の一覧を読めなかったとき', () => {
	test('says why in the language of the screen, with the raw reason folded away', async () => {
		answers.connections_list = () =>
			Promise.reject({ code: 'connectionsMalformed', detail: '3 行目が読めません' });

		render(ConnectionManager);

		const shown = await band();
		expect(shown.querySelector('.sentence')?.textContent).toContain(
			i18n.t('fail.connectionsMalformed')
		);
		expect(shown.textContent).not.toContain('[object Object]');
		// **元の文は畳んで出す。**文の中へは入れない。
		expect(shown.querySelector('.sentence')?.textContent).not.toContain('3 行目が読めません');
		expect(shown.querySelector('details')?.open).toBe(false);
		expect(shown.querySelector('details')?.textContent).toContain('3 行目が読めません');
	});
});

describe('~/.ssh/config を読めなかったとき', () => {
	test('explains it in the language of the screen', async () => {
		answers.ssh_config_candidates = () => Promise.reject({ code: 'sshConfigMissing' });
		render(ConnectionManager);

		await fireEvent.click(await screen.findByRole('button', { name: i18n.t('conn.import') }));

		const shown = await band();
		expect(shown.textContent).toContain(i18n.t('fail.sshConfigMissing'));
		// **詳細が無ければ、開く所も出さない。**
		expect(shown.querySelector('details')).toBeNull();
	});

	test('a plain string from an older path still shows as it is', async () => {
		answers.ssh_config_candidates = () => Promise.reject('Timed out');
		render(ConnectionManager);

		await fireEvent.click(await screen.findByRole('button', { name: i18n.t('conn.import') }));

		expect((await band()).textContent).toContain('Timed out');
	});
});
