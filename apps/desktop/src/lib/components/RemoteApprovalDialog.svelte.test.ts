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
 *
 * **用途ごとに別の 6 桁**になってから足した分 ——
 * 6. 「走らせる許可」と「新しい操作の登録」が、**別の項目として並ぶ**（認証アプリでの名前付き）
 * 7. 片方だけ登録・片方だけ外す、ができる（釦は用途を付けて呼ぶ）
 * 8. QR を出している間、**どちらの用途の QR か**と、アプリに入る名前が読める
 */
import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

import { i18n } from '$lib/i18n/i18n.svelte';

import RemoteApprovalDialog, {
	type RemoteEntry,
	type RemoteSetup
} from './RemoteApprovalDialog.svelte';

beforeEach(() => i18n.set('ja'));
afterEach(cleanup);

const SETUP: RemoteSetup = {
	purpose: 'run',
	label: 'sshboard',
	qrSvg: '<svg data-testid="qr"></svg>',
	manual: 'GEZD GNBV GY3T QOJQ'
};

/** 画面に並ぶ 2 つの項目。**認証アプリでの名前は実行体が決めます。** */
function entries(run: boolean, register: boolean): RemoteEntry[] {
	return [
		{ purpose: 'run', label: 'sshboard', paired: run },
		{ purpose: 'register', label: 'sshboard-register', paired: register }
	];
}

function section(container: HTMLElement, purpose: string) {
	const found = container.querySelector<HTMLElement>(`[data-purpose="${purpose}"]`);
	if (!found) throw new Error(`${purpose} の項目が無い`);
	return within(found);
}

function props(overrides: Record<string, unknown> = {}) {
	return {
		entries: entries(false, false),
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
		const { container } = render(RemoteApprovalDialog, { props: props({ onBegin }) });
		expect(screen.getByText(i18n.t('remote.notRegistered'))).toBeTruthy();
		await fireEvent.click(
			section(container, 'run').getByRole('button', { name: i18n.t('remote.start') })
		);
		expect(onBegin).toHaveBeenCalledWith('run');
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
		const { container } = render(RemoteApprovalDialog, {
			props: props({ entries: entries(true, false), onRemove })
		});
		expect(screen.getByText(i18n.t('remote.registered'))).toBeTruthy();
		await fireEvent.click(
			section(container, 'run').getByRole('button', { name: i18n.t('remote.remove') })
		);
		expect(onRemove).toHaveBeenCalledWith('run');
	});

	test('keeps the seed where redaction can hide it', () => {
		const { container } = render(RemoteApprovalDialog, { props: props({ setup: SETUP }) });
		const seed = screen.getByText('GEZD GNBV GY3T QOJQ');
		expect(seed.closest('[data-secret], [data-secret-area]')).toBeTruthy();
		expect(container.querySelector('[data-secret-area] [data-testid="qr"]')).toBeTruthy();
	});

	test('keeps the code to scan when the dimmed area outside is clicked', async () => {
		// 認証アプリと画面を行き来する間に外を押しても、読ませた QR を捨てない。
		// 閉じると種が捨てられ、アプリに入れた項目が使えなくなるため。
		const onClose = vi.fn();
		const { container } = render(RemoteApprovalDialog, { props: props({ setup: SETUP, onClose }) });
		await fireEvent.click(container.querySelector('.backdrop') as HTMLElement);
		expect(onClose).not.toHaveBeenCalled();
	});

	test('still closes from outside when no code is on screen', async () => {
		const onClose = vi.fn();
		const { container } = render(RemoteApprovalDialog, { props: props({ onClose }) });
		await fireEvent.click(container.querySelector('.backdrop') as HTMLElement);
		expect(onClose).toHaveBeenCalled();
	});

	test('after a mismatch, empties the field and puts the keyboard back in it', async () => {
		// 打ち直しを同じ画面のまま始められるように。QR はそのまま。
		const view = render(RemoteApprovalDialog, { props: props({ setup: SETUP }) });
		const field = screen.getByLabelText(i18n.t('remote.codeLabel')) as HTMLInputElement;
		await fireEvent.input(field, { target: { value: '111111' } });
		await view.rerender(props({ setup: SETUP, failure: i18n.t('fail.remoteCodeMismatch') }));
		expect(field.value).toBe('');
		expect(document.activeElement).toBe(field);
		expect(view.container.querySelector('[data-testid="qr"]')).toBeTruthy();
	});

	test('shows why the last try failed', () => {
		render(RemoteApprovalDialog, { props: props({ setup: SETUP, failure: '6 桁が合いません' }) });
		expect(screen.getByText('6 桁が合いません')).toBeTruthy();
	});

	test('shows a refusal in the screen language and keeps the raw reason folded away', () => {
		// Issue #38。帯は短い文と詳細に分かれて届きます。
		const { container } = render(RemoteApprovalDialog, {
			props: props({
				setup: SETUP,
				failure: { text: i18n.t('fail.secretStore'), detail: 'ストアの言い分' }
			})
		});

		const band = container.querySelector('[role="alert"]');
		expect(band?.querySelector('.sentence')?.textContent).toBe(i18n.t('fail.secretStore'));
		expect(band?.querySelector('details')?.open).toBe(false);
		expect(band?.querySelector('details')?.textContent).toContain('ストアの言い分');
	});

	test('starts with the keyboard on close, not on a button that changes the registration', () => {
		// **開いた勢いの Enter で、登録を外さない・始めない。**
		render(RemoteApprovalDialog, { props: props({ entries: entries(true, true) }) });
		expect(document.activeElement).toBe(screen.getByRole('button', { name: i18n.t('about.close') }));
	});

	test('lists running and registering as two separate entries, each with its name in the app', () => {
		const { container } = render(RemoteApprovalDialog, { props: props() });
		const run = section(container, 'run');
		const register = section(container, 'register');
		expect(run.getByText(i18n.t('remote.run.title'))).toBeTruthy();
		expect(register.getByText(i18n.t('remote.register.title'))).toBeTruthy();
		// **認証アプリで見分ける名前**を、画面でも同じ文字で見せる。
		expect(run.getByText('sshboard')).toBeTruthy();
		expect(register.getByText('sshboard-register')).toBeTruthy();
	});

	test('pairs and unpairs the register entry without touching the run entry', async () => {
		const onBegin = vi.fn();
		const onRemove = vi.fn();
		const { container, rerender } = render(RemoteApprovalDialog, {
			props: props({ entries: entries(true, false), onBegin, onRemove })
		});
		const register = section(container, 'register');
		expect(register.getByText(i18n.t('remote.notPaired'))).toBeTruthy();
		expect(section(container, 'run').getByText(i18n.t('remote.paired'))).toBeTruthy();
		await fireEvent.click(register.getByRole('button', { name: i18n.t('remote.start') }));
		expect(onBegin).toHaveBeenCalledWith('register');

		await rerender(props({ entries: entries(true, true), onBegin, onRemove }));
		await fireEvent.click(
			section(container, 'register').getByRole('button', { name: i18n.t('remote.remove') })
		);
		expect(onRemove).toHaveBeenCalledWith('register');
		expect(onRemove).not.toHaveBeenCalledWith('run');
	});

	test('says which purpose the code on screen is for, and its name in the app', () => {
		render(RemoteApprovalDialog, {
			props: props({ setup: { ...SETUP, purpose: 'register', label: 'sshboard-register' } })
		});
		expect(screen.getByText(i18n.t('remote.register.title'))).toBeTruthy();
		expect(screen.getByText('sshboard-register')).toBeTruthy();
		expect(screen.queryByText(i18n.t('remote.run.title'))).toBeNull();
	});

	test('tells the person to check which purpose the AI is asking a code for', () => {
		render(RemoteApprovalDialog, { props: props({ entries: entries(true, true) }) });
		expect(screen.getByText(i18n.t('remote.pick'))).toBeTruthy();
	});

	test('lists using a saved password as a third entry with its own name in the app', async () => {
		// **3 つ目の用途。**実行用・登録用の数字では、保存したパスワードは使えません。
		const onBegin = vi.fn();
		const { container } = render(RemoteApprovalDialog, {
			props: props({
				entries: [
					...entries(true, true),
					{ purpose: 'password', label: 'sshboard-password', paired: false }
				],
				onBegin
			})
		});
		const password = section(container, 'password');
		expect(password.getByText(i18n.t('remote.password.title'))).toBeTruthy();
		expect(password.getByText('sshboard-password')).toBeTruthy();
		expect(password.getByText(i18n.t('remote.notPaired'))).toBeTruthy();
		// 入れ物が開いている間だけ、と読める。
		expect(password.getByText(i18n.t('remote.password.about'))).toBeTruthy();
		await fireEvent.click(password.getByRole('button', { name: i18n.t('remote.start') }));
		expect(onBegin).toHaveBeenCalledWith('password');
		expect(onBegin).toHaveBeenCalledTimes(1);
	});
});
