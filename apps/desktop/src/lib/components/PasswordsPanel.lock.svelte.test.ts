// @vitest-environment jsdom
/**
 * **パスワードの面 —— 入口と、閉じること。**
 *
 * - 閉じているあいだは、題もユーザー名も出さない（一覧を取りにも行かない）
 * - 入口に出す欄は、**人が選んだ手段のぶんだけ**
 * - 手段がまだ無ければ、最初の設定を案内する。生体認証だけを選ぶ前に、はっきり注意を出す
 * - 使わないまま時間が過ぎたら閉じる。［画面を伏せる］でも閉じる
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invoke(...a) }));

import { i18n } from '$lib/i18n/i18n.svelte';
import { failureOf, fakeVault, type FakeVault } from '$lib/vault/fake-vault';
import { vaultLock } from '$lib/vault/vault-lock.svelte';

import PasswordsPanel from './PasswordsPanel.svelte';

let vault: FakeVault;

function show(start: Parameters<typeof fakeVault>[0] = {}) {
	vault = fakeVault(start);
	invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
		vault.invoke(cmd, args)
	);
	return render(PasswordsPanel);
}

const button = (key: Parameters<typeof i18n.t>[0]) =>
	screen.getByRole('button', { name: i18n.t(key) });

beforeEach(() => invoke.mockReset());

afterEach(() => {
	cleanup();
	vi.useRealTimers();
});

describe('閉じているとき', () => {
	test('shows the door, not the list, and does not even fetch the list', async () => {
		show();

		await screen.findByText(i18n.t('vault.locked.title'));

		expect(screen.queryByText('Shop')).toBeNull();
		expect(vault.called('vault_entries')).toEqual([]);
	});

	test('asks only for the factors the person chose', async () => {
		show({ masterPassword: true, totp: false, biometric: false });
		await screen.findByText(i18n.t('vault.locked.title'));

		expect(screen.getByLabelText(i18n.t('vault.unlock.master'))).toBeTruthy();
		expect(screen.queryByLabelText(i18n.t('vault.unlock.code'))).toBeNull();
		expect(screen.queryByText(i18n.t('vault.unlock.biometric'))).toBeNull();
	});

	test('sends what was typed and opens the list', async () => {
		show({ masterPassword: true, totp: true });
		const master = await screen.findByLabelText(i18n.t('vault.unlock.master'));
		await fireEvent.input(master, { target: { value: 'correct horse' } });
		await fireEvent.input(screen.getByLabelText(i18n.t('vault.unlock.code')), {
			target: { value: ' 123456 ' }
		});

		await fireEvent.click(button('vault.unlock'));

		await screen.findByText('Shop');
		expect(vault.called('vault_unlock')[0].args).toEqual({
			masterPassword: 'correct horse',
			totpCode: '123456'
		});
	});

	test('with biometrics only there is nothing to type, just the button', async () => {
		show({ masterPassword: false, biometric: true });
		await screen.findByText(i18n.t('vault.unlock.biometric'));

		expect(document.querySelectorAll('.vault input')).toHaveLength(0);
		await fireEvent.click(button('vault.unlock'));

		await screen.findByText('Shop');
		expect(vault.called('vault_unlock')[0].args).toEqual({ masterPassword: null, totpCode: null });
	});

	test('says why it stayed shut, in the language on screen, and clears what was typed', async () => {
		show();
		vault.refuse.vault_unlock = failureOf('wrongMasterPassword', { attemptsLeft: 4 });
		const master = (await screen.findByLabelText(
			i18n.t('vault.unlock.master')
		)) as HTMLInputElement;
		await fireEvent.input(master, { target: { value: 'wrong' } });

		await fireEvent.click(button('vault.unlock'));

		const alert = await screen.findByRole('alert');
		expect(alert.textContent).toBe(i18n.t('vault.error.wrongMasterPassword', { left: 4 }));
		expect(screen.queryByText('Shop')).toBeNull();
		await waitFor(() => expect(master.value).toBe(''));
	});
});

describe('最初の設定', () => {
	const fresh = { hasFactor: false, masterPassword: false, masterPasswordStored: false };

	test('guides the person to choose a way to unlock', async () => {
		show(fresh);

		await screen.findByText(i18n.t('vault.setup.title'));

		expect(screen.queryByText(i18n.t('vault.locked.title'))).toBeNull();
		expect(button('vault.factor.master')).toBeTruthy();
		expect(button('vault.factor.totp')).toBeTruthy();
		expect(button('vault.factor.biometric')).toBeTruthy();
	});

	test('warns before biometrics becomes the only way in, and still allows it', async () => {
		show(fresh);
		await fireEvent.click(await screen.findByRole('button', { name: i18n.t('vault.factor.biometric') }));

		expect(screen.getByRole('note').textContent).toBe(i18n.t('vault.biometric.only.warn'));
		// Windows Hello は PIN でも通る、と書いてある。
		expect(screen.getByText(i18n.t('vault.biometric.what')).textContent).toContain('PIN');

		await fireEvent.click(button('vault.biometric.only.start'));

		await waitFor(() =>
			expect(vault.called('vault_set_factor')[0].args).toEqual({
				factor: 'biometric',
				enabled: true
			})
		);
		// 設定しただけでは開かない。入口が出る。
		await screen.findByText(i18n.t('vault.locked.title'));
	});

	test('does not offer biometrics on a computer that cannot do it', async () => {
		vault = fakeVault(fresh);
		vault.biometric = { available: false, reason: 'no reader' };
		invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
			vault.invoke(cmd, args)
		);
		render(PasswordsPanel);
		await fireEvent.click(await screen.findByRole('button', { name: i18n.t('vault.factor.biometric') }));

		await screen.findByText(i18n.t('vault.biometric.unavailable', { detail: 'no reader' }));
		expect((button('vault.biometric.only.start') as HTMLButtonElement).disabled).toBe(true);
	});

	test('setting a master password asks for it twice and refuses a mismatch', async () => {
		show(fresh);
		await fireEvent.click(await screen.findByRole('button', { name: i18n.t('vault.factor.master') }));
		await fireEvent.input(screen.getByLabelText(i18n.t('vault.master.new')), {
			target: { value: 'correct horse' }
		});
		await fireEvent.input(screen.getByLabelText(i18n.t('vault.master.again')), {
			target: { value: 'correct hose' }
		});

		await fireEvent.click(button('vault.master.set'));

		expect(screen.getByRole('alert').textContent).toBe(i18n.t('vault.master.mismatch'));
		expect(vault.called('vault_set_master_password')).toEqual([]);

		await fireEvent.input(screen.getByLabelText(i18n.t('vault.master.again')), {
			target: { value: 'correct horse' }
		});
		await fireEvent.click(button('vault.master.set'));

		await waitFor(() =>
			expect(vault.called('vault_set_master_password')[0].args).toEqual({
				current: null,
				newPassword: 'correct horse'
			})
		);
	});
});

describe('閉じる', () => {
	test('the Lock button closes it and takes the list off the screen', async () => {
		show({ unlocked: true });
		await screen.findByText('Shop');

		await fireEvent.click(button('vault.lock'));

		await screen.findByText(i18n.t('vault.locked.title'));
		expect(screen.queryByText('Shop')).toBeNull();
		expect(vault.called('vault_lock')).toHaveLength(1);
	});

	test('locks by itself after five minutes without use', async () => {
		vi.useFakeTimers();
		show({ unlocked: true });
		await vi.waitFor(() => expect(screen.getByText('Shop')).toBeTruthy());

		await vi.advanceTimersByTimeAsync(5 * 60_000 - 1000);
		expect(vault.called('vault_lock')).toEqual([]);

		await vi.advanceTimersByTimeAsync(1000);

		await vi.waitFor(() => expect(screen.getByText(i18n.t('vault.locked.title'))).toBeTruthy());
		expect(vault.called('vault_lock')).toHaveLength(1);
		expect(screen.getByRole('status').textContent).toBe(i18n.t('vault.autolocked'));
	});

	test('using it starts the five minutes again, and tells the app it is in use', async () => {
		vi.useFakeTimers();
		show({ unlocked: true });
		await vi.waitFor(() => expect(screen.getByText('Shop')).toBeTruthy());

		await vi.advanceTimersByTimeAsync(4 * 60_000);
		await fireEvent.pointerDown(screen.getByText('Shop'));
		await vi.advanceTimersByTimeAsync(4 * 60_000);

		expect(vault.called('vault_lock')).toEqual([]);
		expect(vault.called('vault_touch')).toHaveLength(1);

		await vi.advanceTimersByTimeAsync(60_000);
		await vi.waitFor(() => expect(vault.called('vault_lock')).toHaveLength(1));
	});

	test('hiding the screen from outside locks it too', async () => {
		show({ unlocked: true });
		await screen.findByText('Shop');

		await vaultLock.now();

		await screen.findByText(i18n.t('vault.locked.title'));
		expect(screen.queryByText('Shop')).toBeNull();
	});

	test('goes back to the door when the app says it has already locked', async () => {
		show({ unlocked: true });
		await screen.findByText('Shop');
		// 実行体の側で、先に時間切れになった。
		vault.status = { ...vault.status, unlocked: false };
		vault.refuse.vault_copy_password = failureOf('locked');

		await fireEvent.click(
			screen.getAllByRole('button', { name: i18n.t('vault.copy.password') })[0]
		);

		await screen.findByText(i18n.t('vault.locked.title'));
		expect(screen.getByRole('alert').textContent).toBe(i18n.t('vault.error.locked'));
	});
});

describe('撮影と AI から隠す', () => {
	test('marks the whole screen as covered and not searchable by the agent cursor', async () => {
		show({ unlocked: true });
		await screen.findByText('Shop');

		const root = document.querySelector('section.vault') as HTMLElement;
		expect(root.hasAttribute('data-vault')).toBe(true);
		expect(root.hasAttribute('data-secret-area')).toBe(true);
		expect(root.dataset.coverLabel).toBe(i18n.t('vault.covered'));
	});
});
