// @vitest-environment jsdom
/**
 * **書き出しと取り込みが断られた理由は、表示の言語で出る**（Issue #38）。
 *
 * 「パスフレーズが違います」のような文が、英語の画面でも日本語で出ていました。
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invoke(...a) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({
	open: async () => '/tmp/picked.sshbx',
	save: async () => '/tmp/out.sshbx'
}));

import { i18n } from '$lib/i18n/i18n.svelte';

import BundleDialog from './BundleDialog.svelte';

beforeEach(() => {
	invoke.mockReset();
	invoke.mockImplementation(() => Promise.resolve(undefined));
	i18n.set('en');
});

afterEach(() => cleanup());

function passphraseField(): HTMLInputElement {
	const field = document.querySelector<HTMLInputElement>('input[type="password"]');
	if (!field) throw new Error('パスフレーズの欄が無い');
	return field;
}

async function importWith(rejection: unknown) {
	invoke.mockImplementation((cmd: string) =>
		cmd === 'bundle_import' ? Promise.reject(rejection) : Promise.resolve(undefined)
	);
	render(BundleDialog, {
		props: { mode: 'import', ids: [], onClose: () => {}, onImported: () => {} }
	});
	await fireEvent.click(screen.getByRole('button', { name: i18n.t('bundle.import.pick') }));
	await waitFor(() => expect(passphraseField().disabled).toBe(false));
	await fireEvent.input(passphraseField(), { target: { value: 'not the right one' } });
	await fireEvent.click(screen.getByRole('button', { name: i18n.t('bundle.import.go') }));
	return await screen.findByRole('alert');
}

describe('取り込みが断られたとき', () => {
	test('a wrong passphrase is explained in the language of the screen', async () => {
		const shown = await importWith({ code: 'bundleWrongPassphrase' });

		expect(shown.textContent).toContain(i18n.t('fail.bundleWrongPassphrase'));
		expect(shown.textContent).not.toContain('[object Object]');
	});

	test('what the credential store said stays inside the folded details', async () => {
		const shown = await importWith({ code: 'bundleSecretStore', detail: 'password:test-a: x' });

		expect(shown.querySelector('.sentence')?.textContent).toBe(i18n.t('fail.bundleSecretStore'));
		expect(shown.querySelector('details')?.textContent).toContain('password:test-a: x');
	});
});
