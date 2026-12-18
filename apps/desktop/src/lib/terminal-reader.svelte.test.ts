/**
 * **端末の読み上げ**（2026-12-18・アクセシビリティ）。
 *
 * xterm は字を canvas に描くので、そのままでは読み上げソフトに何も渡りません。
 * `screenReaderMode` を入れると、画面の行を読み上げ用の層にも写します。
 * 出力の多いときに重くなるので、**既定は切**。選んだら次の起動でも残ります。
 */
import { afterEach, describe, expect, test } from 'vitest';

import { TERMINAL_READER_KEY, TerminalReader } from './terminal-reader.svelte';

afterEach(() => {
	localStorage.clear();
});

describe('TerminalReader', () => {
	test('is off until someone turns it on', () => {
		const reader = new TerminalReader();
		reader.init();
		expect(reader.on).toBe(false);
	});

	test('remembers the choice for the next start', () => {
		new TerminalReader().set(true);
		expect(localStorage.getItem(TERMINAL_READER_KEY)).toBe('on');

		const next = new TerminalReader();
		next.init();
		expect(next.on).toBe(true);
	});

	test('switches every open terminal at once, and forgets the ones that left the screen', () => {
		const reader = new TerminalReader();
		const shown = document.createElement('div');
		document.body.append(shown);
		const open = { element: shown, options: { screenReaderMode: false } };
		const gone = { element: document.createElement('div'), options: { screenReaderMode: false } };
		reader.follow(open);
		reader.follow(gone);
		expect(open.options.screenReaderMode, '登録した時点で今の設定を当てる').toBe(false);

		reader.set(true);
		expect(open.options.screenReaderMode).toBe(true);
		// 画面から外れた端末（閉じた・畳んだ）は触らない。閉じた xterm に当てると投げるため。
		expect(gone.options.screenReaderMode).toBe(false);
		shown.remove();
	});

	test('treats anything but "on" in storage as off', () => {
		localStorage.setItem(TERMINAL_READER_KEY, 'yes');
		const reader = new TerminalReader();
		reader.init();
		expect(reader.on).toBe(false);
	});
});
