import { expect, test } from '@playwright/test';

/**
 * **日本語の表紙（`/ja/`）は、開いた瞬間から日本語**（2026-12-24・`tools/build-site-ja.py`）。
 *
 * 検索は `/ja/` を日本語のページとして索引に載せます。前に英語を選んだ人が開いても
 * 英語へ戻してはいけない（hreflang で「ここは日本語」と言っている所が英語で出る）。
 * 中の写真・道具の一覧も、1 段下の住所から正しく読めること。
 */
const SITE = 'http://127.0.0.1:14201';

test('the Japanese front page opens in Japanese even after English was chosen', async ({ page }) => {
	await page.addInitScript(() => {
		try {
			localStorage.setItem('sshboard-site-lang', 'en');
		} catch {
			// 記憶できなくても、下で日本語かどうかを見る。
		}
	});
	await page.goto(`${SITE}/ja/`);
	await page.waitForLoadState('load');
	expect(await page.evaluate(() => document.documentElement.lang)).toBe('ja');
	await expect(page.locator('#lang')).toHaveValue('ja');
	await expect(page.locator('.faq summary').first()).toHaveText(/sshboard/);
	expect(await page.locator('.faq summary').first().innerText()).not.toBe('What is sshboard?');
});

test('everything the Japanese front page loads from the site is there', async ({ page }) => {
	const missing: string[] = [];
	page.on('response', (response) => {
		if (response.url().startsWith(SITE) && response.status() >= 400) {
			missing.push(`${response.status()} ${response.url()}`);
		}
	});
	await page.goto(`${SITE}/ja/`);
	await page.waitForLoadState('networkidle');
	await expect(page.locator('#shot-hero')).toHaveAttribute('src', /shots\/ja\/console\.webp$/);
	expect(await page.locator('#shot-hero').evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0);
	expect(missing, missing.join('\n')).toEqual([]);
});

test('links inside translated text still reach the site after switching language on /ja/', async ({ page }) => {
	// 訳の中のリンクは表紙から見た `./archive.html` で書いてある。1 段下の /ja/ で当て直すと
	// /ja/archive.html（無い）を指していた。
	await page.goto(`${SITE}/ja/`);
	await page.waitForLoadState('load');
	for (const lang of ['de', 'ja', 'en']) {
		await page.locator('#lang').selectOption(lang);
		const href = await page.locator('[data-t="dl.archive"] a').evaluate((a: HTMLAnchorElement) => a.href);
		expect(href, lang).toBe(`${SITE}/archive.html`);
	}
});

test('the English front page still follows the stored choice', async ({ page }) => {
	await page.addInitScript(() => {
		try {
			localStorage.setItem('sshboard-site-lang', 'de');
		} catch {
			// 記憶できなければこの試験は意味を持たないが、落ちて知らせる。
		}
	});
	await page.goto(`${SITE}/index.html`);
	await page.waitForLoadState('load');
	expect(await page.evaluate(() => document.documentElement.lang)).toBe('de');
});
