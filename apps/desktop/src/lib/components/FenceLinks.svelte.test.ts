// @vitest-environment jsdom
/**
 * **許した場所の中のリンクが、どこへ着くか**を設定の画面で見せる（2026-12-24）。
 *
 * 外の席から、許可ディレクトリの中のリンクを通した AI の書き込みが断られた報告があった。
 * 断るのは狙いどおりだが、**断られてから気づく**のでは遅い。人が先に見られるようにする。
 *
 * - 押したときだけ調べる（サーバーで `find` を走らせるので、開くたびには走らせない）
 * - **外へ出るリンクは、色だけでなく字で言う**
 * - 件数で切ったら、切ったと言う（黙って一部だけ見せると「それで全部」に見える）
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest';

const invoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...a: unknown[]) => invoke(...a) }));

import { i18n } from '$lib/i18n/i18n.svelte';

import FenceLinks from './FenceLinks.svelte';

const FOUND = {
	links: [
		{ path: '/srv/app/in', spelled: 'sub', lands: 'inside', real: '/srv/app/sub' },
		{ path: '/srv/app/out', spelled: '/etc', lands: 'outside', real: '/etc' },
		{ path: '/srv/app/gone', spelled: '/nope', lands: 'nowhere', real: null }
	],
	cutShort: false
};

beforeEach(() => {
	invoke.mockReset();
	invoke.mockResolvedValue(FOUND);
});

afterEach(() => cleanup());

async function press() {
	await fireEvent.click(screen.getByRole('button', { name: i18n.t('conn.links.check') }));
}

describe('許した場所の中のリンク', () => {
	test('asks nothing of the server until the person presses the button', async () => {
		render(FenceLinks, { connection: 'web-01' });

		expect(invoke).not.toHaveBeenCalled();
		await press();

		expect(invoke).toHaveBeenCalledWith('remote_fence_links', { connection: 'web-01' });
	});

	test('names where each link lands, in words and not only in colour', async () => {
		render(FenceLinks, { connection: 'web-01' });
		await press();

		const rows = await screen.findAllByRole('listitem');
		expect(rows).toHaveLength(3);
		expect(rows[0].textContent).toContain('/srv/app/in');
		expect(rows[0].textContent).toContain(i18n.t('conn.links.inside'));
		expect(rows[1].textContent).toContain('/etc');
		expect(rows[1].textContent).toContain(i18n.t('conn.links.outside'));
		expect(rows[1].classList.contains('outside')).toBe(true);
		// 先が無いリンクは、書いてある先を見せる（解けた先は無い）。
		expect(rows[2].textContent).toContain('/nope');
		expect(rows[2].textContent).toContain(i18n.t('conn.links.nowhere'));
	});

	test('says so when there are no links inside', async () => {
		invoke.mockResolvedValue({ links: [], cutShort: false });
		render(FenceLinks, { connection: 'web-01' });
		await press();

		expect(await screen.findByText(i18n.t('conn.links.none'))).toBeTruthy();
	});

	test('says it stopped early instead of passing a part off as the whole', async () => {
		invoke.mockResolvedValue({ ...FOUND, cutShort: true });
		render(FenceLinks, { connection: 'web-01' });
		await press();

		expect(await screen.findByText(i18n.t('conn.links.cut', { count: '3' }))).toBeTruthy();
	});

	test('shows why it could not look, as an alert', async () => {
		invoke.mockRejectedValue('繋がっていません');
		render(FenceLinks, { connection: 'web-01' });
		await press();

		const alert = await screen.findByRole('alert');
		expect(alert.textContent).toContain(i18n.t('conn.links.fail', { detail: '' }).trim());
	});

	test('keeps paths out of screenshots like the other connection details', async () => {
		render(FenceLinks, { connection: 'web-01' });
		await press();

		await waitFor(() => expect(screen.getAllByRole('listitem')).toHaveLength(3));
		for (const row of screen.getAllByRole('listitem')) {
			expect(row.querySelector('[data-secret]'), row.textContent ?? '').toBeTruthy();
		}
	});
});
