import { expect, test } from '@playwright/test';

import { stage } from './scenes';

/**
 * **人の画面からの［名前を変える］［消す］**（Phase 2・2026-12-08）。
 *
 * ファイルを 1 つ選んだときだけ、サーバー側の面の下に出ます。
 * 狭い窓でも**面の右端からはみ出さず**、消す前の確かめの文が**折り返して収まる**こと。
 */
const FILE = 'remote-file-7.log';

for (const width of [860, 1300]) {
	for (const locale of ['ja', 'de']) {
		test(`stays inside the server pane (${locale} ${width})`, async ({ page }) => {
			// Arrange
			await stage(page, 'busy', { locale, theme: 'light', width, height: 720 });
			await page.locator('nav.tabs [data-agent-view="files"]').click();
			const entry = page.locator(`[data-remote-entry="${FILE}"] button`);
			await entry.waitFor();

			// Act —— 1 つ選び、消すの確かめまで進める。
			await entry.click();
			const actions = page.locator('.actions');
			await expect(actions).toBeVisible();
			// 並んだ 3 つの釦（名前・権限・消す）も、面の中に収まる。
			await expect(actions.locator('button')).toHaveCount(3);
			const idleRight = await page
				.locator(`[data-remote-entry="${FILE}"]`)
				.evaluate((li) => li.closest('ul')!.getBoundingClientRect().right);
			for (const button of await actions.locator('button').all()) {
				const box = (await button.boundingBox())!;
				expect(box.x + box.width, 'idle right edge').toBeLessThanOrEqual(idleRight + 1);
			}
			await actions.locator('button.danger').click();
			const ask = actions.locator('[role="alert"]');
			await expect(ask).toContainText(FILE);

			// Assert
			const pane = await page.locator(`[data-remote-entry="${FILE}"]`).evaluate((li) => {
				const box = li.closest('ul')!.getBoundingClientRect();
				return { left: box.left, right: box.right };
			});
			for (const element of await actions.locator('button, [role="alert"]').all()) {
				const box = (await element.boundingBox())!;
				expect(box.x, 'left edge').toBeGreaterThanOrEqual(pane.left - 1);
				expect(box.x + box.width, 'right edge').toBeLessThanOrEqual(pane.right + 1);
			}
		});
	}
}

test('picking a second file hides the actions (one file at a time)', async ({ page }) => {
	await stage(page, 'busy', { locale: 'en', theme: 'light', width: 1100, height: 720 });
	await page.locator('nav.tabs [data-agent-view="files"]').click();
	const files = page.locator('[data-remote-entry$=".log"] button');
	await files.first().waitFor();

	await files.nth(0).click();
	await expect(page.locator('.actions')).toBeVisible();
	await files.nth(1).click();

	// **複数を一度に消す口は作らない。**
	await expect(page.locator('.actions')).toHaveCount(0);
});
