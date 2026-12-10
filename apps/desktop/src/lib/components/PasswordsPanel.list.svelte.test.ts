// @vitest-environment jsdom
/**
 * **パスワードの面 —— 開いているとき**（一覧・探す・写す・表示・消す・足す・直す・設定）。
 *
 * いちばん大事なこと —— **パスワードは、人が［表示］を押すまで画面に来ない。**
 * 写すときは実行体が直接クリップボードへ書くので、画面を通りません。
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invoke(...a) }));

import { i18n } from '$lib/i18n/i18n.svelte';
import { fakeVault, SAMPLE_PASSWORD, type FakeVault } from '$lib/vault/fake-vault';

import PasswordsPanel from './PasswordsPanel.svelte';

let vault: FakeVault;

async function open(start: Parameters<typeof fakeVault>[0] = {}) {
	vault = fakeVault({ unlocked: true, ...start });
	invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
		vault.invoke(cmd, args)
	);
	const view = render(PasswordsPanel);
	await vi.waitFor(() => expect(screen.getByText(i18n.t('vault.lock'))).toBeTruthy());
	return view;
}

const button = (key: Parameters<typeof i18n.t>[0]) =>
	screen.getByRole('button', { name: i18n.t(key) });

/** 題からその行を取る。 */
function row(title: string): HTMLElement {
	return screen.getByText(title).closest('li') as HTMLElement;
}

beforeEach(() => invoke.mockReset());

afterEach(() => {
	cleanup();
	vi.useRealTimers();
});

describe('一覧', () => {
	test('lists titles and usernames but never a password', async () => {
		await open();
		await screen.findByText('Shop');

		expect(screen.getByText('Bank')).toBeTruthy();
		expect(screen.getAllByText('demo-user')).toHaveLength(1);
		expect(document.body.textContent).not.toContain(SAMPLE_PASSWORD);
		expect(vault.called('vault_reveal')).toEqual([]);
	});

	test('narrows the list as the person types', async () => {
		await open();
		await screen.findByText('Shop');

		await fireEvent.input(screen.getByRole('searchbox'), { target: { value: 'bank' } });

		expect(screen.queryByText('Shop')).toBeNull();
		expect(screen.getByText('Bank')).toBeTruthy();

		await fireEvent.input(screen.getByRole('searchbox'), { target: { value: 'zzz' } });
		expect(screen.getByText(i18n.t('vault.nomatch', { query: 'zzz' }))).toBeTruthy();
	});

	test('says so when nothing is saved yet', async () => {
		vault = fakeVault({ unlocked: true });
		vault.entries = [];
		invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) =>
			vault.invoke(cmd, args)
		);
		render(PasswordsPanel);

		await screen.findByText(i18n.t('vault.empty'));
	});
});

describe('写す・表示', () => {
	test('copying asks the app to write the clipboard; the password never reaches the screen', async () => {
		await open();
		await screen.findByText('Shop');

		await fireEvent.click(
			within(row('Shop')).getByRole('button', { name: i18n.t('vault.copy.password') })
		);

		await waitFor(() => expect(vault.called('vault_copy_password')[0].args).toEqual({ id: 'a1' }));
		expect((await screen.findByRole('status')).textContent).toBe(
			i18n.t('vault.copied.password', { secs: 30 })
		);
		expect(vault.called('vault_reveal')).toEqual([]);
		expect(document.body.textContent).not.toContain(SAMPLE_PASSWORD);
	});

	test('Show reveals one password, and it hides itself after thirty seconds', async () => {
		vi.useFakeTimers();
		await open();
		await vi.waitFor(() => expect(screen.getByText('Shop')).toBeTruthy());

		await fireEvent.click(within(row('Shop')).getByRole('button', { name: i18n.t('vault.show') }));

		await vi.waitFor(() => expect(within(row('Shop')).getByText(SAMPLE_PASSWORD)).toBeTruthy());
		expect(vault.called('vault_reveal')[0].args).toEqual({ id: 'a1' });
		// ほかの行は伏せたまま。
		expect(within(row('Bank')).queryByText(SAMPLE_PASSWORD)).toBeNull();

		await vi.advanceTimersByTimeAsync(29_000);
		expect(within(row('Shop')).getByText(SAMPLE_PASSWORD)).toBeTruthy();

		await vi.advanceTimersByTimeAsync(1_000);
		await vi.waitFor(() => expect(document.body.textContent).not.toContain(SAMPLE_PASSWORD));
	});

	test('Hide takes it off the screen at once', async () => {
		await open();
		await screen.findByText('Shop');
		await fireEvent.click(within(row('Shop')).getByRole('button', { name: i18n.t('vault.show') }));
		await within(row('Shop')).findByText(SAMPLE_PASSWORD);

		await fireEvent.click(within(row('Shop')).getByRole('button', { name: i18n.t('vault.hide') }));

		expect(document.body.textContent).not.toContain(SAMPLE_PASSWORD);
	});
});

describe('消す', () => {
	test('asks first, with the keyboard on the safe answer', async () => {
		await open();
		await screen.findByText('Shop');

		await fireEvent.click(within(row('Shop')).getByRole('button', { name: i18n.t('vault.delete') }));

		const dialog = screen.getByRole('dialog', { name: i18n.t('vault.delete.title') });
		expect(dialog.textContent).toContain('Shop');
		expect(document.activeElement).toBe(
			within(dialog).getByRole('button', { name: i18n.t('vault.delete.no') })
		);
		expect(vault.called('vault_remove')).toEqual([]);
	});

	test('answering no deletes nothing', async () => {
		await open();
		await screen.findByText('Shop');
		await fireEvent.click(within(row('Shop')).getByRole('button', { name: i18n.t('vault.delete') }));

		await fireEvent.click(button('vault.delete.no'));

		expect(vault.called('vault_remove')).toEqual([]);
		expect(screen.queryByRole('dialog')).toBeNull();
		expect(screen.getByText('Shop')).toBeTruthy();
	});

	test('answering yes deletes that one', async () => {
		await open();
		await screen.findByText('Shop');
		await fireEvent.click(within(row('Shop')).getByRole('button', { name: i18n.t('vault.delete') }));

		await fireEvent.click(
			within(screen.getByRole('dialog')).getByRole('button', { name: i18n.t('vault.delete.yes') })
		);

		await waitFor(() => expect(screen.queryByText('Shop')).toBeNull());
		expect(vault.called('vault_remove')[0].args).toEqual({ id: 'a1' });
		expect(screen.getByText('Bank')).toBeTruthy();
	});
});

describe('足す・直す', () => {
	test('refuses to save without a title or a password', async () => {
		await open();
		await fireEvent.click(button('vault.add'));

		await fireEvent.click(button('vault.save'));
		expect(screen.getByRole('alert').textContent).toBe(i18n.t('vault.need.title'));

		await fireEvent.input(screen.getByLabelText(i18n.t('vault.field.title')), {
			target: { value: 'Mail' }
		});
		await fireEvent.click(button('vault.save'));
		expect(screen.getByRole('alert').textContent).toBe(i18n.t('vault.need.password'));
		expect(vault.called('vault_add')).toEqual([]);
	});

	test('Generate fills in a password the person can see', async () => {
		await open();
		await fireEvent.click(button('vault.add'));
		const field = screen.getByLabelText(i18n.t('vault.field.password')) as HTMLInputElement;
		expect(field.type).toBe('password');

		await fireEvent.click(button('vault.generate'));

		expect(field.value).toHaveLength(20);
		expect(field.type).toBe('text');
	});

	test('saves a new login with what was typed', async () => {
		await open();
		await fireEvent.click(button('vault.add'));
		await fireEvent.input(screen.getByLabelText(i18n.t('vault.field.title')), {
			target: { value: ' Mail ' }
		});
		await fireEvent.input(screen.getByLabelText(i18n.t('vault.field.username')), {
			target: { value: 'demo-user' }
		});
		await fireEvent.input(screen.getByLabelText(i18n.t('vault.field.password')), {
			target: { value: SAMPLE_PASSWORD }
		});

		await fireEvent.click(button('vault.save'));

		await waitFor(() =>
			expect(vault.called('vault_add')[0].args).toEqual({
				entry: { title: 'Mail', username: 'demo-user', url: '', note: '' },
				password: SAMPLE_PASSWORD
			})
		);
		// 一覧へ戻る。
		await screen.findByRole('searchbox');
	});

	test('editing starts with an empty password field and keeps the old one when left empty', async () => {
		await open();
		await screen.findByText('Shop');
		await fireEvent.click(within(row('Shop')).getByRole('button', { name: i18n.t('vault.edit') }));

		const field = screen.getByLabelText(i18n.t('vault.field.password')) as HTMLInputElement;
		expect(field.value).toBe('');
		expect(vault.called('vault_reveal')).toEqual([]);
		await fireEvent.input(screen.getByLabelText(i18n.t('vault.field.title')), {
			target: { value: 'Shop 2' }
		});

		await fireEvent.click(button('vault.save'));

		await waitFor(() =>
			expect(vault.called('vault_update')[0].args).toEqual({
				id: 'a1',
				entry: {
					title: 'Shop 2',
					username: 'demo-user',
					url: 'https://shop.example.invalid',
					note: ''
				},
				password: null
			})
		);
	});

	test('Cancel goes back without saving', async () => {
		await open();
		await fireEvent.click(button('vault.add'));

		await fireEvent.click(button('vault.cancel'));

		await screen.findByRole('searchbox');
		expect(vault.called('vault_add')).toEqual([]);
	});
});

describe('解錠の設定', () => {
	async function openSettings(start: Parameters<typeof fakeVault>[0]) {
		await open(start);
		await fireEvent.click(button('vault.settings'));
	}

	const factorRow = (factor: string) =>
		document.querySelector(`[data-factor="${factor}"]`) as HTMLElement;

	test('keeps warning while biometrics is the only way in', async () => {
		await openSettings({ biometric: true, masterPassword: false, masterPasswordStored: false });

		expect(screen.getByRole('note').textContent).toBe(i18n.t('vault.biometric.only.warn'));
	});

	test('does not warn once there is a master password as well', async () => {
		await openSettings({ biometric: true, masterPassword: true });

		expect(screen.queryByRole('note')).toBeNull();
	});

	test('the last factor cannot be removed', async () => {
		await openSettings({ biometric: false, masterPassword: true });

		const remove = within(factorRow('masterPassword')).getByRole('button', {
			name: i18n.t('vault.factor.remove')
		}) as HTMLButtonElement;

		expect(remove.disabled).toBe(true);
	});

	test('removing a factor asks first, safe answer focused, then turns it off', async () => {
		await openSettings({ biometric: true, masterPassword: true });

		await fireEvent.click(
			within(factorRow('biometric')).getByRole('button', { name: i18n.t('vault.factor.remove') })
		);
		const dialog = screen.getByRole('dialog', { name: i18n.t('vault.factor.remove.title') });
		expect(document.activeElement).toBe(
			within(dialog).getByRole('button', { name: i18n.t('vault.factor.remove.no') })
		);
		expect(vault.called('vault_set_factor')).toEqual([]);

		await fireEvent.click(
			within(dialog).getByRole('button', { name: i18n.t('vault.factor.remove.yes') })
		);

		await waitFor(() =>
			expect(vault.called('vault_set_factor')[0].args).toEqual({
				factor: 'biometric',
				enabled: false
			})
		);
	});

	test('turning biometrics on goes through the app, which shows the system window', async () => {
		await openSettings({ biometric: false, masterPassword: true });

		await fireEvent.click(
			within(factorRow('biometric')).getByRole('button', { name: i18n.t('vault.factor.use') })
		);

		await waitFor(() =>
			expect(vault.called('vault_set_factor')[0].args).toEqual({
				factor: 'biometric',
				enabled: true
			})
		);
		expect(screen.getByText(i18n.t('vault.biometric.what')).textContent).toContain('PIN');
	});

	test('registering an authenticator shows the code to scan and confirms with six digits', async () => {
		await openSettings({ masterPassword: true });

		await fireEvent.click(
			within(factorRow('totp')).getByRole('button', { name: i18n.t('vault.totp.begin') })
		);

		await waitFor(() => expect(document.querySelector('[data-fake-qr]')).not.toBeNull());
		expect(screen.getByText('TEST TEST TEST TEST')).toBeTruthy();
		await fireEvent.input(screen.getByLabelText(i18n.t('vault.totp.code')), {
			target: { value: '123456' }
		});
		await fireEvent.click(button('vault.totp.confirm'));

		await waitFor(() =>
			expect(vault.called('vault_totp_confirm')[0].args).toEqual({ code: '123456' })
		);
	});

	test('changing the master password asks for the current one', async () => {
		await openSettings({ masterPassword: true });

		await fireEvent.click(
			within(factorRow('masterPassword')).getByRole('button', {
				name: i18n.t('vault.master.change')
			})
		);
		await fireEvent.input(screen.getByLabelText(i18n.t('vault.master.current')), {
			target: { value: 'correct horse' }
		});
		await fireEvent.input(screen.getByLabelText(i18n.t('vault.master.new')), {
			target: { value: 'new sample' }
		});
		await fireEvent.input(screen.getByLabelText(i18n.t('vault.master.again')), {
			target: { value: 'new sample' }
		});
		const form = screen.getByLabelText(i18n.t('vault.master.new')).closest('form') as HTMLElement;
		await fireEvent.click(
			within(form).getByRole('button', { name: i18n.t('vault.master.change') })
		);

		await waitFor(() =>
			expect(vault.called('vault_set_master_password')[0].args).toEqual({
				current: 'correct horse',
				newPassword: 'new sample'
			})
		);
	});
});
