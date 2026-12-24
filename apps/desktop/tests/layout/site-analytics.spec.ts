import { expect, test, type Page } from '@playwright/test';

/**
 * **配布ページのアクセス解析は、本番の住所でだけ動く**（2026-12-24・`site/analytics.js`）。
 *
 * - 手元や試験で開いても Google へ何も送らない（試験の訪問が数に混ざらない）
 * - 本番の住所では解析の札を読み込み、**CSP がそれを止めない**（止めると数が 0 のまま誰も気づかない）
 *
 * 本番の住所は、手元の配布ページを `page.route` で差し替えて作ります。Google へは実際には出しません。
 */
const SITE = 'http://127.0.0.1:14201';
const PRODUCTION = 'https://meta-taro.github.io/sshboard';
const PAGES = ['index.html', 'ja/index.html', 'archive.html', 'roadmap.html', 'cases/fence.html'];

/** Google へ向かった要求を数え、実際には外へ出さない。 */
async function catchGoogle(page: Page): Promise<string[]> {
	const asked: string[] = [];
	await page.route(/googletagmanager\.com|google-analytics\.com/, async (route) => {
		asked.push(route.request().url());
		await route.fulfill({ status: 200, contentType: 'text/javascript', body: '' });
	});
	return asked;
}

/** CSP に止められたものを集める。 */
async function watchCsp(page: Page): Promise<void> {
	await page.addInitScript(() => {
		const seen: string[] = [];
		(window as unknown as { cspBlocked: string[] }).cspBlocked = seen;
		document.addEventListener('securitypolicyviolation', (event) => {
			seen.push(`${event.violatedDirective} ${event.blockedURI}`);
		});
	});
}

for (const file of PAGES) {
	test(`site analytics stay silent off the production host · ${file}`, async ({ page }) => {
		const asked = await catchGoogle(page);
		await page.goto(`${SITE}/${file}`);
		await page.waitForLoadState('load');
		expect(asked).toEqual([]);
		expect(await page.evaluate(() => 'dataLayer' in window)).toBe(false);
		await expect(page.locator('.analytics-note')).toBeVisible();
	});

	test(`site analytics load on the production host and the CSP lets them · ${file}`, async ({
		page
	}) => {
		const asked = await catchGoogle(page);
		await watchCsp(page);
		// 手元の配り口（vite）は表紙の `./x.js` を `/x.js` に書き換えるので、住所の頭ごと受ける。
		await page.route('https://meta-taro.github.io/**', async (route) => {
			const path = new URL(route.request().url()).pathname.replace(/^\/sshboard\//, '/');
			const local = await page.request.get(`${SITE}${path === '/' ? '/index.html' : path}`);
			await route.fulfill({ response: local });
		});
		await page.goto(`${PRODUCTION}/${file}`);
		await page.waitForLoadState('load');
		await expect.poll(() => asked.length).toBeGreaterThan(0);
		expect(asked[0]).toContain('id=G-NQTG8SG4W4');
		const blocked = await page.evaluate(
			() => (window as unknown as { cspBlocked: string[] }).cspBlocked
		);
		expect(blocked.filter((line) => /google/.test(line)), blocked.join('\n')).toEqual([]);
		// 札を defer にしたので、閉じる時にまだ受け渡し中の読み込みが残る。閉じる前に外す。
		await page.unrouteAll({ behavior: 'ignoreErrors' });
	});
}
