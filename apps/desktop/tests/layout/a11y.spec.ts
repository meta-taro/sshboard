import { expect, test, type Page } from '@playwright/test';

import { stage, type Scene } from './scenes';

/**
 * **読み上げ・キーボード・コントラストを、毎回同じ物差しで測る**（2026-12-18）。
 *
 * 読み上げ用の名前やフォーカスの印は、足した日には正しくても、
 * 部品を書き換えた日に黙って外れます。見た目の試験と同じく、描いて測るまで分かりません。
 *
 * 物差しは axe-core（WCAG 2.2 の A と AA）。包み（@axe-core/playwright）は
 * Node 22 を要るので使わず、本体をページへ直に読み込ませます。
 */
// Playwright は apps/desktop で走るので、そこから見た道で足ります（Node の型を持ち込まない）。
const AXE = 'node_modules/axe-core/axe.min.js';
const TAGS = ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22a', 'wcag22aa'];

async function violations(page: Page): Promise<string[]> {
	await page.addScriptTag({ path: AXE });
	const found = await page.evaluate(async (tags) => {
		// @ts-expect-error axe はページへ読み込ませたもの
		const result = await window.axe.run(document, { runOnly: { type: 'tag', values: tags } });
		type Node = {
			target: string[];
			any: { data?: { fgColor?: string; bgColor?: string; contrastRatio?: number } }[];
		};
		// コントラストは、どの色の組みが何対 1 だったかまで出す（直す色を決められるように）。
		const where = (n: Node) => {
			const d = n.any[0]?.data;
			const colors = d?.contrastRatio ? ` (${d.fgColor} on ${d.bgColor} = ${d.contrastRatio})` : '';
			return n.target.join(' ') + colors;
		};
		return result.violations.map(
			(v: { id: string; help: string; nodes: Node[] }) =>
				`${v.id}: ${v.help} — ${v.nodes
					.slice(0, 4)
					.map(where)
					.join(' | ')}${v.nodes.length > 4 ? ` ほか ${v.nodes.length - 4}` : ''}`
		);
	}, TAGS);
	return found;
}

const SCENES: Scene[] = ['fresh', 'busy'];

for (const locale of ['ja', 'en'] as const) {
	for (const theme of ['light', 'dark']) {
		for (const scene of SCENES) {
			test(`a11y · ${locale} · ${theme} · ${scene}`, async ({ page }) => {
				// **動きを減らす設定で測る。**色の移り変わりの途中を拾うと、
				// 本当の色ではない組み（例 1.29:1）で落ちる（Linux の webkit で実際に落ちた）。
				await page.emulateMedia({ reducedMotion: 'reduce' });
				await stage(page, scene, { locale, theme, width: 1100, height: 700 });
				const tabs = page.locator('nav.tabs button');
				const problems: string[] = [];
				for (let n = 0; n < (await tabs.count()); n += 1) {
					await tabs.nth(n).click();
					await page.waitForTimeout(150);
					const view = (await tabs.nth(n).innerText()).trim();
					for (const v of await violations(page)) problems.push(`[${view}] ${v}`);
				}
				expect(problems, problems.join('\n')).toEqual([]);
			});
		}
	}
}

/**
 * **「動きを減らす」設定では、どの面にも動きが残らない**（2026-12-18）。
 *
 * 移り変わりの長さは `--fast` / `--slow` で書き、設定のときは 0 になる作りです。
 * 長さを直に書いた所は、その仕組みから漏れます。
 */
test('nothing moves on any view when the system asks for reduced motion', async ({ page }) => {
	await page.emulateMedia({ reducedMotion: 'reduce' });
	await stage(page, 'busy', { locale: 'en', theme: 'light', width: 1100, height: 700 });
	const tabs = page.locator('nav.tabs button');
	const moving = new Set<string>();
	for (let n = 0; n < (await tabs.count()); n += 1) {
		await tabs.nth(n).click();
		await page.waitForTimeout(150);
		const view = (await tabs.nth(n).innerText()).trim();
		const found = await page.evaluate(() => {
			const seconds = (value: string) =>
				Math.max(...value.split(',').map((part) => parseFloat(part) * (part.trim().endsWith('ms') ? 0.001 : 1)));
			return [...document.querySelectorAll<HTMLElement>('*')]
				.filter((el) => {
					const style = getComputedStyle(el);
					const transition = style.transitionProperty !== 'none' && seconds(style.transitionDuration) > 0;
					const animation = style.animationName !== 'none' && seconds(style.animationDuration) > 0;
					return transition || animation;
				})
				.map((el) => `${el.tagName.toLowerCase()}.${[...el.classList].join('.')}`);
		});
		for (const where of found) moving.add(`[${view}] ${where}`);
	}
	expect([...moving], [...moving].join('\n')).toEqual([]);
});

// 配布ページは playwright.config.ts の 2 つ目の口（vite で site/ を配る）から開く。
const SITE = 'http://127.0.0.1:14201';

test.describe(() => {
	// 配布ページは script-src 'self' で守っているので、物差しを差し込むときだけ外す。
	test.use({ bypassCSP: true });
	for (const file of ['index.html', 'ja/index.html', 'archive.html', 'roadmap.html']) {
	for (const scheme of ['light', 'dark'] as const) {
		test(`a11y · site/${file} · ${scheme}`, async ({ page }) => {
			await page.emulateMedia({ colorScheme: scheme });
			await page.goto(`${SITE}/${file}`);
			await page.waitForLoadState('load');
			const problems = await violations(page);
			expect(problems, problems.join('\n')).toEqual([]);
		});
	}
}
});
