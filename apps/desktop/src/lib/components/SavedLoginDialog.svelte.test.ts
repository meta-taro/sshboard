// @vitest-environment jsdom
/**
 * **AI が保存したパスワードを使いたいときの問い**を、実際に描いて確かめる。
 *
 * AI は中身を読みません。実行体が、AI の握る端末へ直接打ちます。
 * その前の最後の 1 枚がこの窓なので、
 *
 * - **何を・どこへ**打つのかが読める（題・接続・端末、または操作と走る中身）
 * - **押し間違いで「使う」にならない**（焦点は「使わない」・Escape は断る・背景では閉じない）
 * - **閉じていたら、使えない。**その場で開ける欄が出る
 * - **この窓のどこにも、パスワードは出ない**（渡されてもいない）
 * - 「今後も許可」に当たる釦が無い
 *
 * **出てくる値は、どれも見て分かる偽物です。**
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

import { i18n } from '$lib/i18n/i18n.svelte';
import { statusOf } from '$lib/vault/fake-vault';

import SavedLoginDialog, { type SavedLoginAsk } from './SavedLoginDialog.svelte';

beforeEach(() => {
	i18n.set('ja');
});

afterEach(cleanup);

const INTO_CONSOLE: SavedLoginAsk = {
	askId: 1,
	title: 'staging db',
	target: 'console',
	connection: 'test-a',
	console: 3,
	operation: null,
	runs: null,
	submit: true,
	lastLine: 'Password:'
};

const INTO_OPERATION: SavedLoginAsk = {
	askId: 2,
	title: 'staging db',
	target: 'operation',
	connection: 'test-a',
	console: null,
	operation: 'restart-web',
	runs: 'sudo -S systemctl restart web',
	submit: false,
	lastLine: null
};

function mount(over: Record<string, unknown> = {}) {
	const onUse = vi.fn();
	const onDeny = vi.fn();
	const onUnlocked = vi.fn();
	const onUnlockFail = vi.fn();
	render(SavedLoginDialog, {
		props: {
			ask: INTO_CONSOLE,
			connectionName: 'Test A',
			status: statusOf({ unlocked: true }),
			failure: null,
			busy: false,
			onUse,
			onDeny,
			onUnlocked,
			onUnlockFail,
			...over
		}
	});
	return { onUse, onDeny, onUnlocked, onUnlockFail };
}

function text(): string {
	return document.body.textContent ?? '';
}

describe('AI が保存したパスワードを使いたいときの問い', () => {
	test('names the saved login and where it will be typed', () => {
		mount();

		expect(screen.getByRole('alertdialog')).toBeTruthy();
		expect(text()).toContain('AI が保存したパスワードを使いたい');
		expect(text()).toContain('staging db');
		expect(text()).toContain('Test A');
		expect(text()).toContain('端末 #3');
		// **AI に何が渡るのか**も、押す前に読める。
		expect(text()).toContain('パスワードは渡りません');
	});

	test('shows the last line of that console and asks the person to check it', () => {
		mount();

		expect(text()).toContain('その端末の最後の行');
		expect(text()).toContain('Password:');
		expect(text()).toContain('このパスワードを聞いている所か');
	});

	test('says whether Enter will be pressed', () => {
		mount();
		expect(text()).toContain('Enter も押します');
		cleanup();

		mount({ ask: { ...INTO_CONSOLE, submit: false } });
		expect(text()).toContain('Enter は押しません');
	});

	test('for an operation, shows what runs and that using it allows that run', () => {
		mount({ ask: INTO_OPERATION });

		expect(text()).toContain('restart-web');
		expect(text()).toContain('sudo -S systemctl restart web');
		expect(text()).toContain('この 1 回の実行も許可します');
		expect(text()).not.toContain('端末 #');
	});

	test('falls back to the connection id when it has no name', () => {
		mount({ connectionName: undefined });

		expect(text()).toContain('test-a');
	});

	test('puts the focus on the refusing button, so a stray Enter does not use it', () => {
		const { onUse } = mount();

		const deny = screen.getByRole('button', { name: '使わない' });
		expect(document.activeElement).toBe(deny);
		expect(onUse).not.toHaveBeenCalled();
	});

	test('Escape refuses, and the backdrop does nothing', async () => {
		const { onUse, onDeny } = mount();

		const backdrop = document.querySelector('.backdrop');
		if (!(backdrop instanceof HTMLElement)) throw new Error('背景が無い');
		await fireEvent.click(backdrop);
		expect(onDeny).not.toHaveBeenCalled();

		await fireEvent.keyDown(window, { key: 'Escape' });
		expect(onDeny).toHaveBeenCalledTimes(1);
		expect(onUse).not.toHaveBeenCalled();
	});

	test('uses it only when the person presses the button', async () => {
		const { onUse, onDeny } = mount();

		await fireEvent.click(screen.getByRole('button', { name: '使う' }));

		expect(onUse).toHaveBeenCalledTimes(1);
		expect(onDeny).not.toHaveBeenCalled();
	});

	test('offers exactly two answers: no standing approval', () => {
		mount();

		const actions = document.querySelector('.actions');
		const names = Array.from(actions?.querySelectorAll('button') ?? []).map((button) =>
			button.textContent?.trim()
		);
		expect(names).toEqual(['使わない', '使う']);
		expect(text()).toContain('毎回確かめます');
	});

	test('while the vault is locked it cannot be used, and the unlock fields are shown', async () => {
		const { onUse } = mount({ status: statusOf({ unlocked: false, masterPassword: true }) });

		expect(text()).toContain('パスワード管理が閉じています');
		const use = screen.getByRole('button', { name: '使う' });
		expect((use as HTMLButtonElement).disabled).toBe(true);
		await fireEvent.click(use);
		expect(onUse).not.toHaveBeenCalled();
		// 解錠の欄（マスターパスワード）。**字は伏せて打つ欄**で、撮影でも伏せる所にある。
		const field = document.querySelector('input[type="password"]');
		expect(field).toBeTruthy();
		expect(field?.closest('[data-secret-area]')).toBeTruthy();
	});

	test('with the vault open there is no field to type anything into', () => {
		mount();

		expect(document.querySelector('input')).toBeNull();
	});

	test('while the answer is on its way the buttons do not fire twice', async () => {
		const { onUse } = mount({ busy: true });

		const use = screen.getByRole('button', { name: '使う' });
		expect((use as HTMLButtonElement).disabled).toBe(true);
		await fireEvent.click(use);
		expect(onUse).not.toHaveBeenCalled();
	});

	test('shows why it could not be used', () => {
		mount({ failure: '6 桁が合いません' });

		expect(screen.getByRole('alert').textContent).toContain('6 桁が合いません');
	});

	test('marks the connection and the console line so a redacted capture hides them', () => {
		mount();

		const marked = Array.from(document.querySelectorAll('[data-secret]')).map(
			(node) => node.textContent
		);
		expect(marked.join('\n')).toContain('Test A');
		expect(marked.join('\n')).toContain('Password:');
	});

	test('reads in every language without falling back to a key', () => {
		for (const code of ['en', 'ko', 'zh-CN', 'zh-TW', 'de', 'fr', 'es', 'pt-BR', 'ru', 'it']) {
			i18n.set(code);
			mount();
			expect(text(), code).not.toContain('savedLogin.');
			cleanup();
		}
	});
});
