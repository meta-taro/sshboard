// @vitest-environment jsdom
/**
 * **確かめの箱は、キーボードだけで答えられる。**
 *
 * 箱が出ても焦点は裏の画面に残っていて、Tab を何度も押さないと釦に届きませんでした。
 * 閉じたあとの焦点も行き先が無く、キーボードの人は場所を見失います。
 *
 * - **開いたら、焦点は「いいえ」側**（開いた勢いの Enter で、やったことにしない）
 * - `Escape` は「いいえ」
 * - **閉じたら、開く前に居た所へ焦点を返す**
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, test, vi } from 'vitest';

import ConfirmDialog from './ConfirmDialog.svelte';

afterEach(() => {
	cleanup();
	document.body.innerHTML = '';
});

function props(over: Record<string, unknown> = {}) {
	return {
		title: 'Stop the AI?',
		body: 'This closes the door.',
		yes: 'Stop',
		no: 'Keep going',
		onyes: vi.fn(),
		onno: vi.fn(),
		...over
	};
}

/** 箱を開く前に人が居た釦。 */
function opener(): HTMLButtonElement {
	const button = document.createElement('button');
	button.textContent = 'open';
	document.body.appendChild(button);
	button.focus();
	return button;
}

describe('確かめの箱', () => {
	test('starts with the keyboard on the safe answer', () => {
		render(ConfirmDialog, { props: props() });

		expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Keep going' }));
	});

	test('Enter right after it opens does not say yes', async () => {
		const onyes = vi.fn();
		const onno = vi.fn();
		render(ConfirmDialog, { props: props({ onyes, onno }) });

		// 焦点の在る釦で Enter ＝ その釦を押す。
		(document.activeElement as HTMLElement).click();

		expect(onyes).not.toHaveBeenCalled();
		expect(onno).toHaveBeenCalledTimes(1);
	});

	test('Escape answers no', async () => {
		const onyes = vi.fn();
		const onno = vi.fn();
		render(ConfirmDialog, { props: props({ onyes, onno }) });

		await fireEvent.keyDown(window, { key: 'Escape' });

		expect(onno).toHaveBeenCalledTimes(1);
		expect(onyes).not.toHaveBeenCalled();
	});

	test('gives the keyboard back to where the person was when it closes', () => {
		const before = opener();
		const view = render(ConfirmDialog, { props: props() });
		expect(document.activeElement).not.toBe(before);

		view.unmount();

		expect(document.activeElement).toBe(before);
	});

	test('does not throw when the place the person was is gone', () => {
		const before = opener();
		const view = render(ConfirmDialog, { props: props() });
		before.remove();

		expect(() => view.unmount()).not.toThrow();
	});
});
