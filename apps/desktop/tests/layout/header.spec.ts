import { expect, test, type Page } from '@playwright/test';

/**
 * **窓の枠（ヘッダー）が、どの幅でも使えること。**
 *
 * 0.1.27 で、Mac の写真（1100×700）を綺麗にするために製品名とタブを縮めない形にしたら、
 * **Windows では右上の × が 2 段目の左端（高さ 13px）へ落ち、MCP の釦が印だけになりました。**
 * Windows の窓は表示倍率のせいで、論理の幅が 1240px を下回るのが普通です。
 *
 * ここでは**狭い幅から広い幅まで**、日本語と英語で、次が崩れないことを測ります。
 */

/** 860 は 1366×768・150% の窓に近い幅。1240 は狭い窓の規則が切り替わる境目。 */
const WIDTHS = [860, 1000, 1100, 1239, 1240, 1400] as const;
const LOCALES = ['ja', 'en'] as const;

/** 窓の操作の釦の大きさ。これより小さいと、押せないのと同じです。 */
const MIN_CONTROL_PX = 28;
/** 右上の角からのずれの許し。帯の外殻の余白ぶん。 */
const CORNER_SLACK_PX = 24;

async function open(page: Page, locale: string, width: number): Promise<void> {
	await page.addInitScript((code) => {
		try {
			localStorage.setItem('sshboard-locale', code);
		} catch {
			// 保存できない環境でも、既定の言語で測れれば足りる。
		}
	}, locale);
	await page.setViewportSize({ width, height: 700 });
	await page.goto('/');
	await page.locator('header').waitFor();
}

for (const locale of LOCALES) {
	for (const width of WIDTHS) {
		test.describe(`${locale} · ${width}px`, () => {
			test.beforeEach(async ({ page }) => open(page, locale, width));

			test('keeps the close button in the top right corner, big enough to press', async ({
				page
			}) => {
				const close = page.locator('.wc.close');
				await expect(close).toBeVisible();
				const box = await close.boundingBox();
				expect(box, '× が描かれていない').not.toBeNull();
				if (!box) return;
				expect(box.height, '× が潰れている').toBeGreaterThanOrEqual(MIN_CONTROL_PX);
				expect(box.width, '× が潰れている').toBeGreaterThanOrEqual(MIN_CONTROL_PX);
				expect(box.y, '× が上の段に居ない').toBeLessThan(CORNER_SLACK_PX);
				expect(width - (box.x + box.width), '× が右端に居ない').toBeLessThan(CORNER_SLACK_PX);
			});

			test('keeps minimise and maximise beside it', async ({ page }) => {
				const controls = page.locator('.window-controls .wc');
				await expect(controls).toHaveCount(3);
				const boxes = await controls.evaluateAll((els) =>
					els.map((el) => el.getBoundingClientRect().toJSON() as DOMRect)
				);
				const tops = new Set(boxes.map((b) => Math.round(b.top)));
				expect(tops.size, '─ □ × が同じ段に並んでいない').toBe(1);
			});

			test('labels the MCP button in words, not only an icon', async ({ page }) => {
				const mcp = page.locator('button.mcp');
				await expect(mcp).toBeVisible();
				// **見えている字で測る。**隠した字（display: none）も textContent には入るので、
				// それで測ると印だけの釦でも通ってしまいます。
				await expect(mcp).toContainText('MCP', { useInnerText: true });
			});

			test('does not let anything slide under the window controls', async ({ page }) => {
				const overlaps = await page.evaluate(() => {
					const controls = document.querySelector('.window-controls')!.getBoundingClientRect();
					const others = document.querySelectorAll('header > *:not(.window-controls)');
					return [...others]
						.map((el) => ({ cls: el.className, r: el.getBoundingClientRect() }))
						.filter(
							({ r }) =>
								r.width > 0 &&
								r.left < controls.right &&
								r.right > controls.left &&
								r.top < controls.bottom &&
								r.bottom > controls.top
						)
						.map(({ cls }) => cls);
				});
				expect(overlaps, '窓の操作の下に潜った札がある').toEqual([]);
			});

			test('does not cut the product name or push the page sideways', async ({ page }) => {
				const brand = page.locator('.brand');
				await expect(brand).toBeVisible();
				const cut = await brand.evaluate((el) => el.scrollWidth > el.clientWidth + 1);
				expect(cut, '製品名が切れている').toBe(false);
				const sideways = await page.evaluate(
					() => document.documentElement.scrollWidth > window.innerWidth + 1
				);
				expect(sideways, '横スクロールが出ている').toBe(false);
			});
		});
	}
}

/**
 * **広い窓では、ヘッダーが 1 段に収まること**（Issue #37）。
 *
 * 6 つ目のタブ（Passwords）を足したら、英語の画面では 1300px の幅でも
 * MCP の釦だけが 2 段目の左端へ落ちました。上の試験は窓の操作と製品名しか見ておらず、
 * **何段になったかを測っていなかった**ので通っていました。
 *
 * **1240px から上は、出せる言語の全部で 1 段**に収まることを測ります。
 * 1240px は Windows の窓でよく在る幅で、落ちたときの境目でした（1240 と 1241 の両側を測る）。
 * 1500px は、隙間を詰めて長い文言を短くする規則が終わるいまの境目です
 * （1500 と 1501 の両側を測る。詰めない並びは、いちばん長い言語で 1484px 要ります）。
 * 言語の一覧は `src/lib/i18n/locales.ts` の `LOCALES` と揃えること。
 */
const ONE_ROW_WIDTHS = [1240, 1241, 1300, 1400, 1500, 1501] as const;
const ALL_LOCALES = [
	'en',
	'ja',
	'ko',
	'zh-CN',
	'zh-TW',
	'de',
	'fr',
	'es',
	'pt-BR',
	'ru',
	'it'
] as const;

/** 1 段に並んでいるはずの札。左から順。 */
const ROW_ITEMS = [
	'.brand',
	'.tabs',
	'.mask-toggle',
	'.stop-ai',
	'.about-open',
	'button.mcp',
	'.window-controls'
] as const;

interface RowBox {
	selector: string;
	top: number;
	bottom: number;
	left: number;
	width: number;
}

async function rowBoxes(page: Page): Promise<RowBox[]> {
	return page.evaluate((selectors) => {
		return selectors.map((selector) => {
			const el = document.querySelector(`header ${selector}`);
			const r = el?.getBoundingClientRect();
			return {
				selector,
				top: r?.top ?? -1,
				bottom: r?.bottom ?? -1,
				left: r?.left ?? -1,
				width: r?.width ?? 0
			};
		});
	}, ROW_ITEMS);
}

function expectOneRow(boxes: RowBox[]): void {
	for (const box of boxes) {
		expect(box.width, `${box.selector} が描かれていない`).toBeGreaterThan(0);
	}

	// **同じ段 ＝ 縦の範囲が全員で重なる。**高さの違う札（36px と 52px）が混ざるので、
	// 上端の一致ではなく「どの札の上端も、いちばん高い下端より上」で測ります。
	const highestBottom = Math.min(...boxes.map((b) => b.bottom));
	const dropped = boxes.filter((b) => b.top >= highestBottom).map((b) => b.selector);
	expect(dropped, '2 段目へ落ちた札がある').toEqual([]);

	// 左から右へ、決めた順に並んでいること（折り返すと左端へ戻る）。
	const lefts = boxes.map((b) => Math.round(b.left));
	expect(lefts, '札の並びが左から右になっていない').toEqual([...lefts].sort((a, b) => a - b));
}

for (const locale of ALL_LOCALES) {
	for (const width of ONE_ROW_WIDTHS) {
		test(`${locale} · ${width}px keeps every header item on one row`, async ({ page }) => {
			await open(page, locale, width);
			await expect(page.locator('html')).toHaveAttribute('lang', locale);
			expectOneRow(await rowBoxes(page));
		});
	}
}

/**
 * **字の幅が広い書体でも、ヘッダーが 1 段に収まること。**
 *
 * `system-ui` が何になるかは OS が決めます。Linux では DejaVu Sans になることが多く、
 * macOS や Windows の標準の書体より 1 割ほど幅が広い。幅を決め打ちした境目だけで
 * 詰めていたので、Linux では 1240px と 1501px の独・仏・西・露が 2 段になりました。
 *
 * どの OS の試験でも同じ崩れを拾えるように、**字の間を 1px 広げて**幅の広い書体を真似ます
 * （13px の字で 1 割弱。DejaVu Sans との差に近い）。描いたあとで広げるので、
 * **あとから幅が変わっても並びを選び直すこと**も一緒に測っています。
 * 収めるために削ってよいのは飾りだけ —— 製品名・タブの文言・MCP の字は残ること。
 */
const WIDER_FONT_CSS = 'header, header * { letter-spacing: 1px; }';

/**
 * 並びの選び直しは、幅が変わった次の描画の手前で走る。
 * 変わったのを知る描画・選び直す描画・その結果が出る描画で、3 回待つ。
 */
const FRAMES_TO_SETTLE = 3;

async function settle(page: Page): Promise<void> {
	await page.evaluate(async (frames) => {
		for (let n = 0; n < frames; n += 1) {
			await new Promise<void>((done) => requestAnimationFrame(() => done()));
		}
	}, FRAMES_TO_SETTLE);
}

for (const locale of ALL_LOCALES) {
	for (const width of ONE_ROW_WIDTHS) {
		test(`${locale} · ${width}px stays on one row with a wider font`, async ({ page }) => {
			await open(page, locale, width);
			await expect(page.locator('html')).toHaveAttribute('lang', locale);
			await page.addStyleTag({ content: WIDER_FONT_CSS });
			await settle(page);

			expectOneRow(await rowBoxes(page));

			await expect(page.locator('button.mcp')).toContainText('MCP', { useInnerText: true });
			const cut = await page.evaluate(() =>
				[...document.querySelectorAll('header .brand, header .tabs button')]
					.filter((el) => el.scrollWidth > el.clientWidth + 1)
					.map((el) => (el.textContent ?? '').trim())
			);
			expect(cut, '製品名かタブの文言が切れている').toEqual([]);
			const blank = await page.evaluate(() =>
				[...document.querySelectorAll<HTMLElement>('header .tabs button')].filter(
					(el) => el.innerText.trim() === ''
				).length
			);
			expect(blank, 'タブの文言が消えている').toBe(0);
		});
	}
}
