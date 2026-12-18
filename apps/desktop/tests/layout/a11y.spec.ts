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

// 配布ページは playwright.config.ts の 2 つ目の口（vite で site/ を配る）から開く。
const SITE = 'http://127.0.0.1:14201';

test.describe(() => {
	// 配布ページは script-src 'self' で守っているので、物差しを差し込むときだけ外す。
	test.use({ bypassCSP: true });
	for (const file of ['index.html', 'archive.html', 'roadmap.html']) {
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
