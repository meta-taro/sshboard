import { expect, test } from '@playwright/test';

import { lookFindings } from './look';
import { stage } from './scenes';

/**
 * **メニューの「文字を大きく」で、画面の字が本当に大きくなる**（2026-12-22・アクセシビリティ）。
 *
 * 設定は `html` の `font-size` だけを変え、画面側は `rem` で付いてくる作りです。
 * 2026-10-24 に字の段と釦の高さを px で書いてから、**「特大」にしても 576 か所中 4 か所しか
 * 伸びていませんでした**（試験は 1 本も落ちなかった —— 伸びることを誰も測っていなかった）。
 *
 * どの面でも、字の 95% 以上が「特大」で伸びることを測ります。
 */
const AT_LEAST = 0.95;

test('almost every piece of text grows when the text size is set to extra large', async ({ page }) => {
	await stage(page, 'busy', { locale: 'ja', theme: 'light', width: 1100, height: 700 });
	const tabs = page.locator('nav.tabs button');
	const sizes = () =>
		page.evaluate(() =>
			[...document.querySelectorAll<HTMLElement>('body *')]
				// 端末の字は xterm が px で描く（別の口で大きさを渡している）ので数えない。
				.filter((el) => !el.closest('.xterm'))
				.filter((el) => [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent!.trim()))
				.filter((el) => el.getBoundingClientRect().width > 0)
				.map((el) => ({ what: `${el.tagName.toLowerCase()}.${[...el.classList].join('.')}`, px: parseFloat(getComputedStyle(el).fontSize) }))
		);

	const stuck: string[] = [];
	let counted = 0;
	for (let n = 0; n < (await tabs.count()); n += 1) {
		await page.evaluate(() => document.documentElement.removeAttribute('data-text-size'));
		await tabs.nth(n).click({ force: true });
		await page.waitForTimeout(200);
		const view = (await tabs.nth(n).innerText()).trim();
		const before = await sizes();
		await page.evaluate(() => document.documentElement.setAttribute('data-text-size', 'xlarge'));
		await page.waitForTimeout(200);
		const after = await sizes();
		for (let i = 0; i < Math.min(before.length, after.length); i += 1) {
			counted += 1;
			if (after[i].px <= before[i].px + 0.5) stuck.push(`[${view}] ${before[i].what.replace(/\.svelte-[a-z0-9]+/g, '')}（${before[i].px}px）`);
		}
	}

	expect(counted, '字を 1 つも数えられていない').toBeGreaterThan(100);
	const grew = 1 - stuck.length / counted;
	expect(grew, `伸びない字 ${stuck.length} / ${counted}:\n${[...new Set(stuck)].slice(0, 40).join('\n')}`).toBeGreaterThanOrEqual(AT_LEAST);
});

/**
 * **「特大」「最大」（200%）でも崩れない**（2026-12-22）。字が本当に伸びるようになったので、
 * 伸びた字で見栄えの物差しを当てます。窓の大きさは見栄えの試験と同じ 3 つ。
 *
 * 言語は**出している 11 言語すべて**（`src/lib/i18n/locales.ts` と同じ並び）。
 * 2026-12-24 に、日本語では出ずドイツ語の 200% でだけタブが窓の外へ出ていた ——
 * 試していない言語の崩れは、試すまで見えない。
 */
const ALL_LOCALES = ['en', 'ja', 'ko', 'zh-CN', 'zh-TW', 'de', 'fr', 'es', 'pt-BR', 'ru', 'it'] as const;

for (const locale of ALL_LOCALES) for (const size of ['xlarge', 'xxlarge'] as const) for (const [width, height] of [
	[860, 600],
	[1100, 700],
	[1400, 900]
] as const) {
	test(`nothing breaks on any view at ${size} text · ${locale} · ${width}×${height}`, async ({ page }) => {
		await page.addInitScript((s) => {
			try {
				localStorage.setItem('sshboard-text-size', s);
			} catch {
				// 保存できなければ下で属性を直に当てる。
			}
		}, size);
		await stage(page, 'busy', { locale, theme: 'light', width, height });
		await page.evaluate((s) => document.documentElement.setAttribute('data-text-size', s), size);
		const tabs = page.locator('nav.tabs button');
		const problems: string[] = [];
		for (let n = 0; n < (await tabs.count()); n += 1) {
			await tabs.nth(n).click({ force: true });
			await page.waitForTimeout(200);
			const view = (await tabs.nth(n).innerText()).trim();
			for (const finding of await lookFindings(page)) problems.push(`[${view}] ${finding}`);
		}
		expect(problems, problems.join('\n')).toEqual([]);
	});
}
