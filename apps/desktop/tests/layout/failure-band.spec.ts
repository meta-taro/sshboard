import { expect, test } from '@playwright/test';

import { setFailure } from './fake-tauri';
import { stage } from './scenes';

/**
 * **断られた理由の赤い帯**（Issue #35）。
 *
 * 文は表示の言語で出て、実行体やサーバーが言った元の文は「詳細」に畳まれます。
 * 元の文は長い 1 行やパスを含むので、**開いても窓の右端からはみ出さない**こと。
 *
 * `SSHBOARD_SHOTS` に置き場所を渡すと、目で見るための写真も残します（合否には使いません）。
 */
const SHOTS = (globalThis as { process?: { env: Record<string, string | undefined> } }).process
	?.env.SSHBOARD_SHOTS;

const FILE = 'remote-file-7.log';
/** 元の文の見本。**区切りの無い長い 1 行**（折り返せないと、はみ出す）。 */
const RAW = `${'x'.repeat(240)} /srv/app/${'y'.repeat(120)}`;

for (const width of [860, 1300]) {
	for (const locale of ['en', 'ja', 'de']) {
		test(`a refused delete shows a sentence and a folded detail (${locale} ${width})`, async ({
			page
		}, info) => {
			// Arrange —— ファイルを 1 つ選び、消すの確かめまで進める。
			await stage(page, 'busy', { locale, theme: 'light', width, height: 720 });
			await page.locator('nav.tabs [data-agent-view="files"]').click();
			const entry = page.locator(`[data-remote-entry="${FILE}"] button`);
			await entry.waitFor();
			await entry.click();
			await setFailure(page, 'remote_file_remove', { code: 'serverFailed', detail: RAW });
			await page.locator('.actions button.danger').click();

			// Act —— 消す。実行体が断る。
			await page.locator('.actions [role="alert"] ~ button.danger').click();

			// Assert —— 帯は 1 文で、元の文は見えていない。
			const band = page.locator('.failure[role="alert"]');
			await expect(band).toBeVisible();
			await expect(band.locator('.sentence')).not.toBeEmpty();
			await expect(band.locator('.sentence')).not.toContainText('x'.repeat(20));
			await expect(band.locator('.raw')).toBeHidden();

			// 開くと元の文が全部読め、窓の中に収まる。
			await band.locator('summary').click();
			await expect(band.locator('.raw')).toBeVisible();
			await expect(band.locator('.raw')).toHaveText(RAW);
			for (const part of [band, band.locator('.raw')]) {
				const box = (await part.boundingBox())!;
				expect(box.x, 'left edge').toBeGreaterThanOrEqual(0);
				expect(box.x + box.width, 'right edge').toBeLessThanOrEqual(width);
			}
			const scrollsSideways = await page.evaluate(
				() => document.documentElement.scrollWidth > document.documentElement.clientWidth
			);
			expect(scrollsSideways).toBe(false);

			if (SHOTS && info.project.name === 'chromium' && width === 1300 && locale === 'en') {
				await page.screenshot({ path: `${SHOTS}/f1-error-en.png` });
			}
		});
	}
}
