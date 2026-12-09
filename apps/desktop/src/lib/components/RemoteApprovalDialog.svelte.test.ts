// @vitest-environment jsdom
/**
 * **出先の許可（6 桁）の登録**（2026-12-04・オーナーの決定）。
 *
 * 出先で画面のボタンを押せないと、作業がそこで止まります。
 * スマホの認証アプリを机の前で 1 回登録すれば、出先では RC で 6 桁を打ち返すだけで通ります。
 * **画面の指示どおりに進めれば済む**ことが条件です。
 *
 * 見張るのは 5 つ。
 * 1. 登録していなければ、始める釦が出る
 * 2. 始めたら QR と手打ち用の文字列が出て、6 桁を打って確かめられる
 * 3. **6 桁でないものは送らない**（打ち間違いを、確かめる前に止める）
 * 4. 登録済みなら、そう言い、外せる
 * 5. **手打ち用の種は伏せられる所に置く**（撮影の伏せ字に乗る）
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

import { i18n } from '$lib/i18n/i18n.svelte';

import RemoteApprovalDialog from './RemoteApprovalDialog.svelte';

beforeEach(() => i18n.set('ja'));
afterEach(cleanup);

const SETUP = { qrSvg: '<svg data-testid="qr"></svg>', manual: 'GEZD GNBV GY3T QOJQ' };

function props(overrides: Record<string, unknown> = {}) {
	return {
		registered: false,
		setup: null,
		failure: null,
		onBegin: vi.fn(),
		onConfirm: vi.fn(),
		onRemove: vi.fn(),
		onClose: vi.fn(),
		...overrides
	};
}

describe('出先の許可の登録', () => {
	test('offers to start when nothing is registered', async () => {
		const onBegin = vi.fn();
		render(RemoteApprovalDialog, { props: props({ onBegin }) });
		expect(screen.getByText(i18n.t('remote.notRegistered'))).toBeTruthy();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('remote.start') }));
		expect(onBegin).toHaveBeenCalled();
	});

	test('shows the code to scan and confirms with six digits', async () => {
		const onConfirm = vi.fn();
		const { container } = render(RemoteApprovalDialog, {
			props: props({ setup: SETUP, onConfirm })
		});
		expect(container.querySelector('[data-testid="qr"]')).toBeTruthy();
		expect(screen.getByText('GEZD GNBV GY3T QOJQ')).toBeTruthy();

		const field = screen.getByLabelText(i18n.t('remote.codeLabel'));
		await fireEvent.input(field, { target: { value: '005 924' } });
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('remote.confirm') }));
		expect(onConfirm).toHaveBeenCalledWith('005924');
	});

	test('does not send anything that is not six digits', async () => {
		const onConfirm = vi.fn();
		render(RemoteApprovalDialog, { props: props({ setup: SETUP, onConfirm }) });
		const field = screen.getByLabelText(i18n.t('remote.codeLabel'));
		await fireEvent.input(field, { target: { value: '12345' } });
		const confirm = screen.getByRole('button', { name: i18n.t('remote.confirm') });
		expect((confirm as HTMLButtonElement).disabled).toBe(true);
		await fireEvent.click(confirm);
		expect(onConfirm).not.toHaveBeenCalled();
	});

	test('says it is registered and can take it away', async () => {
		const onRemove = vi.fn();
		render(RemoteApprovalDialog, { props: props({ registered: true, onRemove }) });
		expect(screen.getByText(i18n.t('remote.registered'))).toBeTruthy();
		await fireEvent.click(screen.getByRole('button', { name: i18n.t('remote.remove') }));
		expect(onRemove).toHaveBeenCalled();
	});

	test('keeps the seed where redaction can hide it', () => {
		const { container } = render(RemoteApprovalDialog, { props: props({ setup: SETUP }) });
		const seed = screen.getByText('GEZD GNBV GY3T QOJQ');
		expect(seed.closest('[data-secret], [data-secret-area]')).toBeTruthy();
		expect(container.querySelector('[data-secret-area] [data-testid="qr"]')).toBeTruthy();
	});

	test('shows why the last try failed', () => {
		render(RemoteApprovalDialog, { props: props({ setup: SETUP, failure: '6 桁が合いません' }) });
		expect(screen.getByText('6 桁が合いません')).toBeTruthy();
	});

	test('starts with the keyboard on close, not on a button that changes the registration', () => {
		// **開いた勢いの Enter で、登録を外さない・始めない。**
		render(RemoteApprovalDialog, { props: props({ registered: true }) });
		expect(document.activeElement).toBe(screen.getByRole('button', { name: i18n.t('about.close') }));
	});
});
