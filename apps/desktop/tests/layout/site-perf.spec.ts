import { expect, test, type Page } from '@playwright/test';

/**
 * **配布ページの速さで、点数を落とす 2 つの癖を見張る**（2026-12-25・Lighthouse の初回の測り）。
 *
 * 1. 表紙は、もう出ている文と同じ訳を当て直していた。中身が同じでも作り直すと、
 *    ブラウザは「最も大きな文が描けた時刻」を後ろへずらす（モバイルで LCP 5.6 秒）。
 * 2. 版の一覧は、GitHub から届いた行で表が伸び、下の物を押し下げていた（CLS 0.39）。
 */
const SITE = 'http://127.0.0.1:14201';

/** 訳の付いた要素の中身が、読み込みのあいだに作り直された鍵を集める。 */
async function rewritesDuringLoad(page: Page, path: string, stored: string) {
	await page.addInitScript((lang) => {
		try {
			localStorage.setItem('sshboard-site-lang', lang);
		} catch {
			// 記憶できなければ、ページの言語かブラウザの言語で開く。
		}
		const w = window as unknown as { __rewrites: string[] };
		w.__rewrites = [];
		new MutationObserver((records) => {
			for (const r of records) {
				const owner = (r.target as Element).closest?.('[data-t]');
				// 読み込みの途中で HTML が足されるのは数えない。作り直しは、前の中身を外す。
				if (r.removedNodes.length > 0 && owner && owner.getAttribute('data-t') !== 'dl.this') {
					w.__rewrites.push(owner.getAttribute('data-t') ?? '');
				}
			}
		}).observe(document, { childList: true, subtree: true });
	}, stored);
	await page.goto(`${SITE}/${path}`);
	await page.waitForLoadState('load');
	return page.evaluate(() => [...new Set((window as unknown as { __rewrites: string[] }).__rewrites)]);
}

test('the English front page does not rebuild text it already shows', async ({ page }) => {
	const rebuilt = await rewritesDuringLoad(page, 'index.html', 'en');
	expect(rebuilt, rebuilt.join(', ')).toEqual([]);
});

test('the Japanese front page does not rebuild text it already shows', async ({ page }) => {
	const rebuilt = await rewritesDuringLoad(page, 'ja/index.html', 'ja');
	expect(rebuilt, rebuilt.join(', ')).toEqual([]);
});

test('the release list arriving does not shove the page around', async ({ page }) => {
	await page.setViewportSize({ width: 1350, height: 940 });
	const releases = Array.from({ length: 40 }, (_, i) => ({
		tag_name: `v0.1.${80 - i}`,
		html_url: `https://github.com/meta-taro/sshboard/releases/tag/v0.1.${80 - i}`,
		published_at: '2026-12-01T00:00:00Z',
		draft: false,
		prerelease: false,
		assets: [
			{ name: `sshboard_0.1.${80 - i}_universal.dmg`, size: 20_000_000, browser_download_url: 'https://example.invalid/a.dmg' },
			{ name: `sshboard_0.1.${80 - i}_x64-setup.exe`, size: 10_000_000, browser_download_url: 'https://example.invalid/a.exe' }
		]
	}));
	await page.route('https://api.github.com/**', async (route) => {
		await new Promise((r) => setTimeout(r, 400));
		await route.fulfill({ json: releases });
	});
	await page.addInitScript(() => {
		const w = window as unknown as { __cls: number };
		w.__cls = 0;
		new PerformanceObserver((list) => {
			for (const e of list.getEntries() as unknown as { value: number; hadRecentInput: boolean }[]) {
				if (!e.hadRecentInput) w.__cls += e.value;
			}
		}).observe({ type: 'layout-shift', buffered: true });
	});
	await page.goto(`${SITE}/archive.html`);
	await expect(page.locator('#archive tr')).toHaveCount(40);
	await page.waitForTimeout(200);
	const cls = await page.evaluate(() => (window as unknown as { __cls: number }).__cls);
	// Lighthouse が「良い」とする 0.1 未満。
	expect(cls).toBeLessThan(0.1);
});

for (const [path, lang] of [
	['index.html', 'en'],
	['ja/index.html', 'ja']
] as const) {
	test(`the screenshots already in the right language are not reloaded · ${path}`, async ({ page }) => {
		// 同じ住所を入れ直しても、ブラウザは読み直して「いちばん大きな絵が出た時刻」を後ろへずらす。
		await page.addInitScript((stored) => {
			try {
				localStorage.setItem('sshboard-site-lang', stored);
			} catch {
				// 記憶できなければ、ページの言語で開く。
			}
			const w = window as unknown as { __srcSet: string[] };
			w.__srcSet = [];
			new MutationObserver((records) => {
				for (const r of records) w.__srcSet.push((r.target as Element).id);
			}).observe(document, { attributes: true, attributeFilter: ['src'], subtree: true });
		}, lang);
		await page.goto(`${SITE}/${path}`);
		await page.waitForLoadState('load');
		const reset = await page.evaluate(() =>
			(window as unknown as { __srcSet: string[] }).__srcSet.filter((id) => id.startsWith('shot-'))
		);
		expect(reset, reset.join(', ')).toEqual([]);
	});
}

test.describe('screenshots are served as WebP', () => {
	test.use({ viewport: { width: 412, height: 823 }, deviceScaleFactor: 1.75 });

	test('the hero and every screenshot load as WebP', async ({ page }) => {
		await page.addInitScript(() => {
			try {
				localStorage.setItem('sshboard-site-lang', 'en');
			} catch {
				// 記憶できなければブラウザの言語（英語）で開く。
			}
		});
		await page.goto(`${SITE}/index.html`);
		await page.waitForLoadState('load');
		await expect.poll(() => page.locator('#shot-hero').evaluate((img: HTMLImageElement) => img.currentSrc)).toMatch(/\/shots\/en\/console\.webp$/);
		const pngs = await page.evaluate(() =>
			[...document.querySelectorAll('img')].map((img) => img.getAttribute('src') ?? '').filter((s) => /shots\/.*\.png$/.test(s))
		);
		expect(pngs).toEqual([]);
	});

	test('switching to Japanese swaps the screenshots to the Japanese WebP', async ({ page }) => {
		await page.goto(`${SITE}/index.html`);
		await page.waitForLoadState('load');
		await page.locator('#lang').selectOption('ja');
		const hero = page.locator('#shot-hero');
		await expect.poll(() => hero.evaluate((img: HTMLImageElement) => img.currentSrc)).toMatch(/\/shots\/ja\/console\.webp$/);
		expect(await hero.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(1100);
	});
});
