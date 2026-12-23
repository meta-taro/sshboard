import { expect, test, type Page } from '@playwright/test';

import { fakeTauri, opened } from './fake-tauri';
import { stage } from './scenes';

/**
 * **Windows のハイコントラスト（強制色）でも、選んだ物と焦点が見える**（2026-12-23・アクセシビリティ）。
 *
 * 強制色では、背景の色と影（box-shadow）が OS の色で塗り潰されます。
 * 「押されている」「いま見ている」を背景の色だけで描いていると、**押した物と押していない物が同じに見える**。
 * 焦点を影だけで描いていると、**焦点がどこにも見えない**。
 *
 * 強制色の再現は chromium にしか無いので、chromium だけで測ります。
 */
test.skip(({ browserName }) => browserName !== 'chromium', '強制色の再現は chromium だけにある');

test.use({ forcedColors: 'active' });

/** 背景と影は強制色で消えるので、それ以外で見分けが付くかを比べる。 */
async function stateFindings(page: Page): Promise<string[]> {
	return page.evaluate(() => {
		const STATES = ['aria-pressed', 'aria-selected', 'aria-current'] as const;
		// 強制色の地（Canvas）。透明はその上に乗るだけなので、同じ地として扱う。
		const canvas = getComputedStyle(document.body).backgroundColor;
		const fill = (c: string) => (c === canvas || /rgba\(.*, 0\)$/.test(c) || c === 'transparent' ? 'canvas' : c);
		// 太字だけは数えない（ハイコントラストで見る人には、太さの差は合図として弱い）。
		const look = (el: Element) => {
			const s = getComputedStyle(el);
			const before = getComputedStyle(el, '::before');
			const after = getComputedStyle(el, '::after');
			return [
				s.color,
				fill(s.backgroundColor),
				s.borderTopColor,
				s.borderTopStyle,
				s.borderTopWidth,
				s.borderBottomColor,
				s.borderBottomStyle,
				s.borderBottomWidth,
				s.borderLeftStyle,
				s.borderLeftWidth,
				s.outlineStyle,
				s.outlineWidth,
				s.textDecorationLine,
				before.content,
				before.borderTopStyle,
				fill(before.backgroundColor),
				after.content,
				after.borderTopStyle,
				fill(after.backgroundColor)
			].join('|');
		};
		const on = (el: Element, attr: string) => {
			const v = el.getAttribute(attr);
			return v !== null && v !== 'false';
		};
		const name = (el: Element) => (el.getAttribute('aria-label') || el.textContent || '').trim().replace(/\s+/g, ' ').slice(0, 30);
		const found: string[] = [];
		for (const attr of STATES) {
			for (const chosen of document.querySelectorAll(`[${attr}]`)) {
				if (!on(chosen, attr) || chosen.getBoundingClientRect().width === 0) continue;
				const peers = [...(chosen.parentElement?.children ?? [])].filter(
					(el) => el !== chosen && el.tagName === chosen.tagName && el.hasAttribute(attr) && !on(el, attr) && el.getBoundingClientRect().width > 0
				);
				// 「いまの物」の印は、中の子（印の絵）で付いていてもよい。
				const markedInside = chosen.querySelectorAll('svg, [class*="mark"]').length;
				for (const peer of peers) {
					if (look(chosen) !== look(peer)) continue;
					if (markedInside > peer.querySelectorAll('svg, [class*="mark"]').length) continue;
					found.push(`${attr}: 「${name(chosen)}」と「${name(peer)}」が同じに見える`);
				}
			}
		}
		return found;
	});
}

test('chosen tabs and toggles still look chosen in forced colors', async ({ page }) => {
	await stage(page, 'busy', { locale: 'ja', theme: 'light', width: 1400, height: 900 });
	const tabs = page.locator('nav.tabs button');
	// 面のタブは「いまの面」を読み上げにも渡す（印が無いと、この試験にも読み上げにも見えない）。
	await expect(page.locator('nav.tabs button[aria-current="page"]')).toHaveCount(1);
	const problems: string[] = [];
	for (let n = 0; n < (await tabs.count()); n += 1) {
		await tabs.nth(n).click({ force: true });
		await page.waitForTimeout(200);
		const view = (await tabs.nth(n).innerText()).trim();
		for (const f of await stateFindings(page)) problems.push(`[${view}] ${f}`);
	}
	expect([...new Set(problems)], [...new Set(problems)].join('\n')).toEqual([]);
});

/** Tab を押しながら、焦点の輪が見えない所を集める（強制色では影が消えるので、輪＝outline だけを数える）。 */
async function unseenFocus(page: Page, presses: number, where: string): Promise<string[]> {
	const unseen: string[] = [];
	for (let n = 0; n < presses; n += 1) {
		await page.keyboard.press('Tab');
		const seen = await page.evaluate(() => {
			const el = document.activeElement as HTMLElement | null;
			if (!el || el === document.body || el.closest('.xterm')) return '';
			const s = getComputedStyle(el);
			const ring = s.outlineStyle !== 'none' && parseFloat(s.outlineWidth) > 0;
			const what = `${el.tagName.toLowerCase()}「${(el.getAttribute('aria-label') || el.textContent || '').trim().slice(0, 24)}」`;
			return ring ? '' : what;
		});
		if (seen) unseen.push(`[${where}] ${seen}`);
	}
	return unseen;
}

test('the keyboard focus is visible on every view in forced colors', async ({ page }) => {
	await stage(page, 'busy', { locale: 'ja', theme: 'light', width: 1400, height: 900 });
	const tabs = page.locator('nav.tabs button');
	const unseen: string[] = [];
	for (let n = 0; n < (await tabs.count()); n += 1) {
		await tabs.nth(n).click({ force: true });
		await page.waitForTimeout(200);
		const view = (await tabs.nth(n).innerText()).trim();
		unseen.push(...(await unseenFocus(page, 30, view)));
	}
	expect([...new Set(unseen)], [...new Set(unseen)].join('\n')).toEqual([]);
});

test('the keyboard focus is visible inside every menu dialog in forced colors', async ({ page }) => {
	await fakeTauri(page, {
		session_status: { open: [opened('web-01', 'Web server')], active: 'web-01' },
		operation_proposal: null,
		check_proposal: null,
		remote_status: [
			{ purpose: 'run', label: 'sshboard', paired: true },
			{ purpose: 'register', label: 'sshboard-register', paired: false }
		],
		standing_list: []
	});
	await page.setViewportSize({ width: 1100, height: 700 });
	const openMenu = async () => {
		await page.goto('/');
		await page.locator('button.brand').click();
	};
	await openMenu();
	const names = (
		await page.locator('.view-menu .view-row').filter({ hasText: /This app|このアプリ/ }).locator('button').allTextContents()
	).map((name) => name.trim());
	const unseen: string[] = [];
	let measured = 0;
	for (const name of names) {
		await openMenu();
		await page.locator('.view-menu .view-row button', { hasText: name }).first().click();
		const shown = await page
			.locator('[role="dialog"], [role="alertdialog"]')
			.first()
			.waitFor({ timeout: 3000 })
			.then(() => true)
			.catch(() => false);
		if (!shown) continue;
		measured += 1;
		await page.waitForTimeout(100);
		unseen.push(...(await unseenFocus(page, 12, name)));
	}
	expect(measured, '窓を 1 つも測れていない').toBeGreaterThan(5);
	expect([...new Set(unseen)], [...new Set(unseen)].join('\n')).toEqual([]);
});
