// @vitest-environment jsdom
/**
 * **人の答えは、読んだ問いの番号と一緒に返す。**
 *
 * 前の問いが時間切れで下りた直後に、AI が別の問い（別の題・別の端末）を出すことがあります。
 * 人が前の窓で押した［使う］が、あとの問いに効いてはいけません。
 *
 * - 押した答えは、**窓に出ていた問いの番号**を付けて実行体へ送る
 * - 実行体が「問いが変わりました」と断ったら、**いまの問いを取り直して描き直し**、そう言う
 * - 描き直したあとも、焦点は「使わない」のまま
 *
 * **出てくる値は、どれも見て分かる偽物です。**
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

import { i18n } from '$lib/i18n/i18n.svelte';
import { failureOf, statusOf } from '$lib/vault/fake-vault';

import type { SavedLoginAsk } from './SavedLoginDialog.svelte';
import SavedLoginGate from './SavedLoginGate.svelte';

interface Call {
	readonly cmd: string;
	readonly args: unknown;
}

let calls: Call[] = [];
let replies: Record<string, unknown> = {};
let refuse: Record<string, unknown> = {};

vi.mock('@tauri-apps/api/core', () => ({
	invoke: async (cmd: string, args: unknown) => {
		calls.push({ cmd, args });
		if (cmd in refuse) {
			const refusal = refuse[cmd];
			delete refuse[cmd];
			throw refusal;
		}
		return cmd in replies ? replies[cmd] : null;
	}
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => undefined }));

function ask(askId: number, title: string): SavedLoginAsk {
	return {
		askId,
		title,
		target: 'console',
		connection: 'test-a',
		console: 3,
		operation: null,
		runs: null,
		submit: false,
		lastLine: 'Password:'
	};
}

function answers(): unknown[] {
	return calls.filter((call) => call.cmd === 'saved_login_answer').map((call) => call.args);
}

beforeEach(() => {
	i18n.set('ja');
	calls = [];
	refuse = {};
	replies = { saved_login_request: ask(7, 'first entry'), vault_status: statusOf({ unlocked: true }) };
});

afterEach(cleanup);

describe('保存したパスワードの問いに、人が答える', () => {
	test('sends the answer together with the number of the question that was on screen', async () => {
		render(SavedLoginGate, { props: { nameOf: () => 'Test A' } });
		await screen.findByText('first entry');

		await fireEvent.click(screen.getByRole('button', { name: '使う' }));

		await waitFor(() => expect(answers()).toEqual([{ askId: 7, allow: true }]));
	});

	test('a refusal also carries the number', async () => {
		render(SavedLoginGate, { props: { nameOf: () => 'Test A' } });
		await screen.findByText('first entry');

		await fireEvent.click(screen.getByRole('button', { name: '使わない' }));

		await waitFor(() => expect(answers()).toEqual([{ askId: 7, allow: false }]));
	});

	test('when the question changed, it redraws the current one and says so', async () => {
		render(SavedLoginGate, { props: { nameOf: () => 'Test A' } });
		await screen.findByText('first entry');
		// 押す直前に、実行体の側では問いが入れ替わっていた。
		replies.saved_login_request = ask(8, 'second entry');
		refuse.saved_login_answer = failureOf('askChanged');

		await fireEvent.click(screen.getByRole('button', { name: '使う' }));

		await screen.findByText('second entry');
		expect(screen.queryByText('first entry')).toBeNull();
		expect(screen.getByRole('alert').textContent).toContain('問いが変わりました');
		expect(document.activeElement).toBe(screen.getByRole('button', { name: '使わない' }));
		// **前の番号での答えは、送り直さない。**次に押したものは、新しい番号で出る。
		await fireEvent.click(screen.getByRole('button', { name: '使わない' }));
		await waitFor(() =>
			expect(answers()).toEqual([
				{ askId: 7, allow: true },
				{ askId: 8, allow: false }
			])
		);
	});

	test('when the question is simply gone, the window comes down', async () => {
		render(SavedLoginGate, { props: { nameOf: () => 'Test A' } });
		await screen.findByText('first entry');
		replies.saved_login_request = null;
		refuse.saved_login_answer = failureOf('askChanged');

		await fireEvent.click(screen.getByRole('button', { name: '使う' }));

		await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
	});
});
