// @vitest-environment jsdom
/**
 * **パスワードの面 —— 一覧から消えた項目を探して戻す。**
 *
 * もう 1 つのアプリと同時に保存すると、項目が一覧から消えることがあります
 * （項目とパスワードは、資格情報ストアに残っています）。解錠の設定の面に、探す釦を置きます。
 *
 * - 押したときだけ探す（面を開いただけでは探さない）
 * - 戻した件数と題を出し、一覧を読み直す
 * - 見つからなければ、そう言う。読めない項目があれば、触っていないことも言う
 * - 断られたら、理由を出す
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invoke(...a) }));

import { i18n } from '$lib/i18n/i18n.svelte';
import { failureOf, fakeVault, type FakeVault } from '$lib/vault/fake-vault';

import PasswordsPanel from './PasswordsPanel.svelte';

let vault: FakeVault;

const button = (key: Parameters<typeof i18n.t>[0]) =>
	screen.getByRole('button', { name: i18n.t(key) });

async function openSettings() {
	vault = fakeVault({ unlocked: true });
	invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
		vault.invoke(cmd, args)
	);
	render(PasswordsPanel);
	await screen.findByText('Shop');
	await fireEvent.click(button('vault.settings'));
}

beforeEach(() => invoke.mockReset());
afterEach(cleanup);

describe('見つからない項目を探す', () => {
	test('does not search until the person presses the button', async () => {
		await openSettings();

		expect(button('vault.recover')).toBeTruthy();
		expect(vault.called('vault_recover_dropped')).toEqual([]);
	});

	test('says how many came back, names them, and reads the list again', async () => {
		await openSettings();
		const listedBefore = vault.called('vault_entries').length;
		vault.recovered = { titles: ['Mail', 'Library'], skipped: 0 };

		await fireEvent.click(button('vault.recover'));

		const result = await screen.findByRole('status');
		expect(result.textContent).toContain(
			i18n.t('vault.recover.found', { count: 2, titles: 'Mail, Library' })
		);
		expect(result.textContent).not.toContain(i18n.t('vault.recover.skipped', { count: 0 }));
		expect(vault.called('vault_recover_dropped')).toHaveLength(1);
		expect(vault.called('vault_entries').length).toBe(listedBefore + 1);
	});

	test('the recovered login is in the list afterwards', async () => {
		await openSettings();
		vault.recovered = { titles: ['Mail'], skipped: 0 };

		await fireEvent.click(button('vault.recover'));
		await screen.findByRole('status');
		await fireEvent.click(button('vault.back'));

		await screen.findByText('Mail');
	});

	test('says so when nothing was missing', async () => {
		await openSettings();

		await fireEvent.click(button('vault.recover'));

		const result = await screen.findByRole('status');
		expect(result.textContent).toBe(i18n.t('vault.recover.none'));
	});

	test('says that unreadable items were left untouched', async () => {
		await openSettings();
		vault.recovered = { titles: [], skipped: 3 };

		await fireEvent.click(button('vault.recover'));

		const result = await screen.findByRole('status');
		expect(result.textContent).toContain(i18n.t('vault.recover.none'));
		expect(result.textContent).toContain(i18n.t('vault.recover.skipped', { count: 3 }));
	});

	test('shows the reason when this system cannot list what is stored', async () => {
		await openSettings();
		vault.refuse.vault_recover_dropped = failureOf('enumerateUnsupported');

		await fireEvent.click(button('vault.recover'));

		const alert = await screen.findByRole('alert');
		expect(alert.textContent).toBe(i18n.t('vault.error.enumerateUnsupported'));
		expect(screen.queryByRole('status')).toBeNull();
	});
});
