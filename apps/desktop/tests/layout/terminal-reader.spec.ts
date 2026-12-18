import { expect, test, type Page } from '@playwright/test';

import { fakeTauri, opened } from './fake-tauri';

/**
 * **端末の読み上げを、メニューから入れられる**（2026-12-18・アクセシビリティ）。
 *
 * xterm は字を canvas に描くので、読み上げソフトには何も渡りません。
 * 入れると、xterm が読み上げ用の層（`.xterm-accessibility`）に画面の行を写します。
 * **既定は切**（出力の多いときに重くなるため）。選んだら読み込み直しても残ります。
 *
 * 端末の開き方は `console-focus.spec.ts` と同じ（誰も握っていなければ、面に入ると開く）。
 */
const VIEWING = 'web-01';
const LAYER = '.console-panes .xterm .xterm-accessibility';

async function openConsole(page: Page): Promise<void> {
	await page.evaluate((connection) => {
		const replies = (window as unknown as { __fakeReplies: Record<string, unknown> }).__fakeReplies;
		replies.console_list = [{ id: 1, connection, holder: 'human' }];
	}, VIEWING);
	await page.getByRole('button', { name: '端末', exact: true }).click();
	await page.locator('.console-panes .xterm').first().waitFor();
}

test('the terminal can be read aloud once it is turned on in the menu, and it stays on', async ({
	page
}) => {
	await page.addInitScript(() => {
		try {
			localStorage.setItem('sshboard-locale', 'ja');
		} catch {
			// 保存できなくても既定の言語で測れる。
		}
	});
	await fakeTauri(page, {
		session_status: { open: [opened(VIEWING, 'Web server')], active: VIEWING },
		console_holder: null,
		console_list: [],
		connections_list: []
	});
	await page.setViewportSize({ width: 1100, height: 700 });
	await page.goto('/');
	await openConsole(page);
	await expect(page.locator(LAYER), '既定で入っている').toHaveCount(0);

	await page.locator('button.brand').click();
	await page.locator('[data-reader="on"]').click();
	await expect(page.locator(LAYER).first(), 'メニューで入れても層が出ない').toBeAttached();

	await page.reload();
	await openConsole(page);
	await expect(page.locator(LAYER).first(), '読み込み直すと切に戻る').toBeAttached();
});
