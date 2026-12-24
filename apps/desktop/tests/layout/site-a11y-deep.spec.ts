import { expect, test, type Page } from '@playwright/test';

/**
 * **配布ページを、点数では見えない所まで確かめる**（2026-12-24・WCAG 2.2 AA を目安に）。
 *
 * `a11y.spec.ts` の axe は「機械で見つけられる違反」だけを見ます。ここでは、
 * キーボードだけで一通り触れるか・拡大や狭い幅で崩れないか・見出しの順・動きを止められるか
 * —— **点数が 100 でも使えないことがある所**を、全ページで毎回測ります。
 */
const SITE = 'http://127.0.0.1:14201';
const PAGES = [
	'index.html',
	'ja/index.html',
	'archive.html',
	'roadmap.html',
	'cases/certificates.html',
	'cases/mail.html',
	'cases/fence.html'
];
const AXE = 'node_modules/axe-core/axe.min.js';
/** 一通り Tab で回る上限（表紙は道具の一覧が長い）。 */
const MAX_TABS = 400;
/** 読み上げで行き先が分からないリンクの名前（「こちら」だけ、など）。 */
const VAGUE = /^(こちら|ここ|click here|here|more|read more|詳しくはこちら)$/i;

/** axe の違反を重さごとに数える（WCAG の A・AA と best-practice）。 */
async function impacts(page: Page): Promise<Record<string, string[]>> {
	await page.addScriptTag({ path: AXE });
	return page.evaluate(async () => {
		// @ts-expect-error axe はページへ読み込ませたもの
		const result = await window.axe.run(document, {
			runOnly: {
				type: 'tag',
				values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22a', 'wcag22aa', 'best-practice']
			}
		});
		const out: Record<string, string[]> = {};
		for (const v of result.violations as { id: string; impact: string; nodes: { target: string[] }[] }[]) {
			(out[v.impact] ??= []).push(`${v.id} (${v.nodes.map((n) => n.target.join(' ')).slice(0, 3).join(' | ')})`);
		}
		return out;
	});
}

test.describe(() => {
	// 物差し（axe）を差し込むときだけ CSP を外す。
	test.use({ bypassCSP: true });
	for (const file of PAGES) {
		test(`site · no critical or serious axe findings · ${file}`, async ({ page }) => {
			await page.goto(`${SITE}/${file}`);
			await page.waitForLoadState('load');
			const found = await impacts(page);
			const heavy = [...(found.critical ?? []), ...(found.serious ?? [])];
			expect(heavy, heavy.join('\n')).toEqual([]);
			// moderate・minor は数を残す（直すかは一覧を見て決める）。
			test.info().annotations.push({
				type: 'axe',
				description: `moderate ${found.moderate?.length ?? 0} / minor ${found.minor?.length ?? 0}: ${[...(found.moderate ?? []), ...(found.minor ?? [])].join('; ')}`
			});
		});
	}
});

for (const file of PAGES) {
	test(`site · the first Tab is a skip link that lands in the main text · ${file}`, async ({ page, browserName }) => {
		// WebKit は既定で Tab がリンクへ止まらない（Safari の設定と同じ）。キーボードの順は chromium で見る。
		test.skip(browserName === 'webkit', 'WebKit の Tab はリンクを飛ばすのが既定');
		await page.goto(`${SITE}/${file}`);
		await page.waitForLoadState('load');
		await page.keyboard.press('Tab');
		const first = page.locator(':focus');
		await expect(first).toHaveClass(/skip/);
		await expect(first).toBeInViewport();
		const target = (await first.getAttribute('href')) ?? '';
		expect(target).toMatch(/^#/);
		await expect(page.locator(target)).toHaveCount(1);
	});

	test(`site · every Tab stop is visible, outlined and the loop is not trapped · ${file}`, async ({ page, browserName }) => {
		test.skip(browserName === 'webkit', 'WebKit の Tab はリンクを飛ばすのが既定');
		// 滑らかに巻き取ると、測った時にはまだ動いている。止めて測る（止めたときの見え方が本物）。
		await page.emulateMedia({ reducedMotion: 'reduce' });
		await page.goto(`${SITE}/${file}`);
		await page.waitForLoadState('load');
		const problems: string[] = [];
		const seen = new Set<string>();
		let returned = false;
		for (let n = 0; n < MAX_TABS; n += 1) {
			await page.keyboard.press('Tab');
			const info = await page.evaluate(() => {
				const el = document.activeElement as HTMLElement | null;
				if (!el || el === document.body) return null;
				const style = getComputedStyle(el);
				const box = el.getBoundingClientRect();
				const outlined =
					(style.outlineStyle !== 'none' && parseFloat(style.outlineWidth) > 0) ||
					style.boxShadow !== 'none';
				const name = (el.getAttribute('aria-label') || el.textContent || el.getAttribute('title') || '').trim();
				const id = `${el.tagName}#${el.id}.${el.className}|${name.slice(0, 40)}|${Math.round(box.top + scrollY)}`;
				const inView = box.width > 0 && box.height > 0 && box.bottom > 0 && box.top < innerHeight;
				return { id, outlined, inView, name };
			});
			if (!info) {
				returned = true;
				break;
			}
			if (seen.has(info.id)) {
				returned = true;
				break;
			}
			seen.add(info.id);
			if (!info.outlined) problems.push(`枠が見えない: ${info.id}`);
			if (!info.inView) problems.push(`画面の外: ${info.id}`);
			if (!info.name) problems.push(`名前が無い: ${info.id}`);
			if (VAGUE.test(info.name)) problems.push(`行き先の分からない名前: ${info.id}`);
		}
		expect(returned, `Tab が ${MAX_TABS} 回で一周しない（閉じ込め・回りすぎ）`).toBe(true);
		expect(problems, problems.join('\n')).toEqual([]);
	});

	for (const width of [320, 640]) {
		test(`site · nothing spills sideways at ${width}px (200% zoom ≈ 640) · ${file}`, async ({ page }) => {
			await page.setViewportSize({ width, height: 800 });
			await page.goto(`${SITE}/${file}`);
			await page.waitForLoadState('load');
			const spill = await page.evaluate(() => {
				const doc = document.documentElement;
				const wide = [...document.querySelectorAll<HTMLElement>('body *')]
					.filter((el) => {
						if (el.closest('[hidden]')) return false;
						// 自分で横へ巻く箱（表・道具の一覧・狭い幅のナビ）の中身は、ページを押し広げない。
						for (let p = el.parentElement; p; p = p.parentElement) {
							const o = getComputedStyle(p).overflowX;
							if (o === 'auto' || o === 'scroll' || o === 'hidden') return false;
						}
						const box = el.getBoundingClientRect();
						return box.width > 0 && box.right > doc.clientWidth + 1;
					})
					.slice(0, 5)
					.map((el) => `${el.tagName}.${el.className} ${Math.round(el.getBoundingClientRect().right)}`);
				return { over: doc.scrollWidth - doc.clientWidth, wide };
			});
			expect(spill.over, spill.wide.join('\n')).toBeLessThanOrEqual(0);
		});
	}

	test(`site · one visible h1 and no skipped heading levels · ${file}`, async ({ page }) => {
		await page.goto(`${SITE}/${file}`);
		await page.waitForLoadState('load');
		const levels = await page.evaluate(() =>
			[...document.querySelectorAll<HTMLElement>('h1, h2, h3, h4, h5, h6')]
				.filter((h) => h.offsetParent !== null || getComputedStyle(h).position === 'fixed')
				.map((h) => Number(h.tagName[1]))
		);
		expect(levels.filter((l) => l === 1)).toHaveLength(1);
		const skips = levels.flatMap((l, i) => (i > 0 && l > levels[i - 1] + 1 ? [`h${levels[i - 1]} → h${l}`] : []));
		expect(skips, skips.join(', ')).toEqual([]);
	});

	test(`site · reduced motion stops transitions · ${file}`, async ({ page }) => {
		await page.emulateMedia({ reducedMotion: 'reduce' });
		await page.goto(`${SITE}/${file}`);
		await page.waitForLoadState('load');
		const moving = await page.evaluate(() =>
			[...document.querySelectorAll<HTMLElement>('body *')]
				.filter((el) => {
					const s = getComputedStyle(el);
					const long = (v: string) => v.split(',').some((t) => parseFloat(t) > 0);
					return long(s.transitionDuration) || (s.animationName !== 'none' && long(s.animationDuration));
				})
				.slice(0, 5)
				.map((el) => `${el.tagName}.${el.className}`)
		);
		expect(moving, moving.join('\n')).toEqual([]);
	});
}
