/**
 * **窓の中に焦点を閉じ込める**（2026-12-18・アクセシビリティ）。
 *
 * メニューから開く窓の 4 つは、開いても焦点が裏に残り、
 * どの窓も Tab を 1〜2 回押すと裏の画面へ抜けていました（`tests/layout/dialog-keyboard.spec.ts`）。
 */
import { afterEach, describe, expect, test } from 'vitest';

import { keepFocusInside } from './dialog-focus';

function build(): { outside: HTMLButtonElement; dialog: HTMLElement; buttons: HTMLButtonElement[] } {
	document.body.innerHTML = `
		<button id="outside">outside</button>
		<div id="dialog" role="dialog">
			<button id="a">a</button>
			<button id="off" disabled>off</button>
			<input id="b" />
			<button id="skip" tabindex="-1">skip</button>
			<button id="c">c</button>
		</div>`;
	const get = (id: string) => document.getElementById(id) as HTMLButtonElement;
	return {
		outside: get('outside'),
		dialog: get('dialog'),
		buttons: [get('a'), get('b'), get('c')]
	};
}

function tab(target: Element, shift = false): KeyboardEvent {
	const event = new KeyboardEvent('keydown', { key: 'Tab', shiftKey: shift, bubbles: true, cancelable: true });
	target.dispatchEvent(event);
	return event;
}

afterEach(() => {
	document.body.innerHTML = '';
});

describe('keepFocusInside', () => {
	test('moves the focus into the dialog when it opens', () => {
		const { outside, dialog, buttons } = build();
		outside.focus();
		keepFocusInside(dialog);
		expect(document.activeElement).toBe(buttons[0]);
	});

	test('leaves the focus alone when something inside already holds it', () => {
		const { dialog, buttons } = build();
		buttons[2].focus();
		keepFocusInside(dialog);
		expect(document.activeElement).toBe(buttons[2]);
	});

	test('does not take the focus when asked not to (a proposal that appears while typing)', () => {
		const { outside, dialog } = build();
		outside.focus();
		keepFocusInside(dialog, { take: false });
		expect(document.activeElement).toBe(outside);
	});

	test('Tab on the last control comes back to the first, skipping disabled and tabindex=-1', () => {
		const { dialog, buttons } = build();
		keepFocusInside(dialog);
		buttons[2].focus();
		const event = tab(buttons[2]);
		expect(event.defaultPrevented).toBe(true);
		expect(document.activeElement).toBe(buttons[0]);
	});

	test('Shift+Tab on the first control goes round to the last', () => {
		const { dialog, buttons } = build();
		keepFocusInside(dialog);
		buttons[0].focus();
		const event = tab(buttons[0], true);
		expect(event.defaultPrevented).toBe(true);
		expect(document.activeElement).toBe(buttons[2]);
	});

	test('Tab in the middle moves to the next control itself (WebKit skips links by default)', () => {
		const { dialog, buttons } = build();
		keepFocusInside(dialog);
		buttons[1].focus();
		expect(tab(buttons[1]).defaultPrevented).toBe(true);
		expect(document.activeElement).toBe(buttons[2]);
	});

	test('gives the focus back to where it was when the dialog closes', () => {
		const { outside, dialog } = build();
		outside.focus();
		const action = keepFocusInside(dialog);
		action.destroy();
		expect(document.activeElement).toBe(outside);
	});
});
