import { expect, test, type Page } from '@playwright/test';

import { calledWith, emitEvent } from './fake-tauri';
import { stage } from './scenes';

/**
 * **転送の列の面**（人の画面の上げる・落とす）。
 *
 * 行には、長い名前・大きさ・状態・取り消しのボタンが 1 列に並びます。
 * 狭い窓や、語の長い言語で、**窓の右端からはみ出さない**こと。
 * 行が多くても、窓そのものはスクロールしないこと（列の中でスクロールする）。
 *
 * `SSHBOARD_SHOTS` に置き場所を渡すと、目で見るための写真も残します（合否には使いません）。
 */
const SHOTS = (globalThis as { process?: { env: Record<string, string | undefined> } }).process
	?.env.SSHBOARD_SHOTS;
const EVENT = 'transfer-queue://item';

/** 区切りの無い長い名前（折り返せないと、はみ出す）。 */
const LONG = `${'release-candidate-build'.repeat(6)}.tar.gz`;
/** サーバーが言った元の文の見本。**区切りの無い長い 1 行。** */
const RAW = `${'x'.repeat(200)} /srv/app/${'y'.repeat(100)}`;

function item(id: number, over: Record<string, unknown>) {
	return {
		id,
		connection: 'c0',
		direction: id % 2 ? 'up' : 'down',
		name: `file-${id}.log`,
		remoteDir: '/srv/app',
		state: 'waiting',
		done: 0,
		total: 5_000_000,
		failure: null,
		...over
	};
}

async function fill(page: Page): Promise<void> {
	const items = [
		item(1, { name: LONG, state: 'running', done: 1_250_000 }),
		item(2, { state: 'running', done: 4096, total: null }),
		item(3, { state: 'failed', failure: { code: 'serverFailed', detail: RAW } }),
		item(4, { state: 'done', done: 5_000_000 }),
		item(5, { state: 'cancelled' }),
		...Array.from({ length: 12 }, (_, n) => item(6 + n, {}))
	];
	for (const one of items) await emitEvent(page, EVENT, one);
}

for (const width of [640, 860, 1300]) {
	for (const locale of ['en', 'ja', 'de', 'ru']) {
		test(`the queue stays inside the window (${locale} ${width})`, async ({ page }, info) => {
			// Arrange
			await stage(page, 'busy', { locale, theme: 'light', width, height: 720 });
			await page.locator('nav.tabs [data-agent-view="files"]').click();
			await page.locator('[data-side="local"]').waitFor();

			// Act
			await fill(page);
			const queue = page.locator('section.queue');
			await expect(queue).toBeVisible();
			await queue.locator('summary').click();

			// Assert —— 面も、その中の部品も、窓の中に収まる。
			const parts = [
				queue,
				queue.locator('.head'),
				queue.locator('.tools'),
				queue.locator('li').first(),
				queue.locator('li').first().locator('button'),
				queue.locator('.raw')
			];
			for (const part of parts) {
				const box = (await part.boundingBox())!;
				expect(box.x, 'left edge').toBeGreaterThanOrEqual(0);
				expect(box.x + box.width, 'right edge').toBeLessThanOrEqual(width);
			}
			// 列の中の部品は、列の面の右端も越えない。
			const frame = (await queue.boundingBox())!;
			for (const control of await queue.locator('button').all()) {
				const box = await control.boundingBox();
				if (!box) continue;
				expect(box.x + box.width, 'button inside the panel').toBeLessThanOrEqual(
					frame.x + frame.width + 0.5
				);
			}
			const overflow = await page.evaluate(() => ({
				sideways: document.documentElement.scrollWidth > document.documentElement.clientWidth,
				down: document.documentElement.scrollHeight > document.documentElement.clientHeight
			}));
			expect(overflow.sideways, 'the window scrolls sideways').toBe(false);
			expect(overflow.down, 'the window itself scrolls').toBe(false);

			if (SHOTS && info.project.name === 'chromium' && locale === 'en') {
				await page.screenshot({ path: `${SHOTS}/queue-${width}.png` });
			}
		});
	}
}

test('the two panes keep a usable height while the queue is full', async ({ page }) => {
	await stage(page, 'busy', { locale: 'en', theme: 'light', width: 1100, height: 700 });
	await page.locator('nav.tabs [data-agent-view="files"]').click();
	await page.locator('[data-side="local"]').waitFor();

	await fill(page);
	await expect(page.locator('section.queue')).toBeVisible();

	const pane = (await page.locator('[data-side="local"]').boundingBox())!;
	expect(pane.height, 'the file pane was squeezed away').toBeGreaterThan(160);
});

test('cancelling one row asks the engine for that row only', async ({ page }) => {
	await stage(page, 'busy', { locale: 'en', theme: 'light', width: 1100, height: 700 });
	await page.locator('nav.tabs [data-agent-view="files"]').click();
	await emitEvent(page, EVENT, item(1, { state: 'running', done: 100 }));
	await emitEvent(page, EVENT, item(2, {}));

	await page.locator('section.queue li').nth(1).locator('button').click();

	const calls = await calledWith(page, 'transfer_cancel');
	expect(calls.map((call) => call.args)).toEqual([{ id: 2 }]);
});
