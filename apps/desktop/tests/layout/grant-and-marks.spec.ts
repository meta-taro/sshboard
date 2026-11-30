import { expect, test, type Page } from '@playwright/test';

import { fakeTauri, opened } from './fake-tauri';

/**
 * **0.1.48 で見出しと端末の面に足した 2 つ**を、描いて測ります（2026-11-16）。
 *
 * 1. 端末の面の左の並びに出す**印の色**。色の棒が、その接続の札の中に見えていること
 * 2. 出ている**期限付きの許可**の帯。足したことで見出しがはみ出したり、
 *    窓の操作（─ □ ×）の下に潜ったりしないこと（0.1.27 で × が消えた退行と同じ測り方）
 */
const COLORED = 'web-01';
const PLAIN = 'db-01';
const WIDTHS = [860, 1100, 1400] as const;
const LOCALES = ['ja', 'en'] as const;

async function open(page: Page, locale: string, width: number): Promise<void> {
	await page.addInitScript((code) => {
		try {
			localStorage.setItem('sshboard-locale', code);
		} catch {
			// 保存できなくても既定の言語で測れる。
		}
	}, locale);
	await fakeTauri(page, {
		session_status: {
			open: [{ ...opened(COLORED, 'Web server'), color: 'red' }, opened(PLAIN, 'Database')],
			active: COLORED
		},
		console_holder: { holder: null, connection: null },
		console_list: [],
		connections_list: [],
		console_grant_state: { scope: 'new', connection: null, remainingSecs: 3 * 60 * 60 }
	});
	await page.setViewportSize({ width, height: 700 });
	await page.goto('/');
	await page.locator('header').waitFor();
}

/** 許可の枠を開いて閉じる。**開いたときに実行体から読み直す**ので、帯が出ます。 */
async function showGrant(page: Page): Promise<void> {
	await page.locator('button.brand').click();
	await page.locator('.view-menu').getByRole('button').filter({ hasText: /許可|permission/i }).last().click();
	await page.getByRole('dialog').getByRole('button').first().waitFor();
	await page.keyboard.press('Escape');
	await expect(page.locator('.grant-chip')).toBeVisible();
}

for (const locale of LOCALES) {
	for (const width of WIDTHS) {
		test.describe(`${locale} · ${width}px`, () => {
			test.beforeEach(async ({ page }) => open(page, locale, width));

			test('keeps the header inside the window with the grant chip shown', async ({ page }) => {
				await showGrant(page);
				const sideways = await page.evaluate(
					() => document.documentElement.scrollWidth > window.innerWidth + 1
				);
				expect(sideways, '許可の帯で横スクロールが出た').toBe(false);
				const overlaps = await page.evaluate(() => {
					const controls = document.querySelector('.window-controls')?.getBoundingClientRect();
					const chip = document.querySelector('.grant-chip')?.getBoundingClientRect();
					if (!controls || !chip) return null;
					return (
						chip.left < controls.right &&
						chip.right > controls.left &&
						chip.top < controls.bottom &&
						chip.bottom > controls.top
					);
				});
				expect(overlaps, '許可の帯が窓の操作の下に潜った').toBe(false);
			});
		});
	}
}

test.describe('印の色（端末の面）', () => {
	test.beforeEach(async ({ page }) => {
		await open(page, 'ja', 1100);
		await page.getByRole('button', { name: '端末', exact: true }).click();
	});

	test('shows the colour bar inside the coloured connection, and none on the plain one', async ({
		page
	}) => {
		const picks = page.locator('.rail.vertical .pick');
		await expect(picks).toHaveCount(2);
		const bar = picks.nth(0).locator('.mark-bar');
		await expect(bar).toBeVisible();
		const painted = await bar.evaluate((el) => getComputedStyle(el).backgroundColor);
		expect(painted, '色の棒に色が付いていない').not.toMatch(/rgba\(0, 0, 0, 0\)|transparent/);
		const inside = await picks.nth(0).evaluate((pick) => {
			const p = pick.getBoundingClientRect();
			const b = pick.querySelector('.mark-bar')!.getBoundingClientRect();
			return b.left >= p.left && b.right <= p.right && b.top >= p.top && b.bottom <= p.bottom;
		});
		expect(inside, '色の棒が札からはみ出している').toBe(true);
		await expect(picks.nth(1).locator('.mark-bar')).toHaveCount(0);
	});

	test('does not cut the connection name to make room for the bar', async ({ page }) => {
		const name = page.locator('.rail.vertical .pick').nth(0).locator('.who');
		const cut = await name.evaluate((el) => el.scrollWidth > el.clientWidth + 1);
		expect(cut, '色の棒のせいで名前が切れた').toBe(false);
	});
});

/**
 * **色の棒の幅は、名前の長さで変わらない**（2026-11-30・実機の写真）。
 *
 * 名前の長さで棒が伸び縮みし、名前の書き出しが行ごとにずれて「がたがたに見える」と言われた。
 * 名前に掛けたつもりの `flex: 1` が、色の付いた行では先頭の棒に掛かっていたため。
 * **棒は全部同じ大きさで、名前は全部同じ所から始まる**ことを測ります。
 */
test('lines up every coloured connection: same bar, names start at the same x', async ({
	page
}) => {
	await fakeTauri(page, {
		session_status: {
			open: [
				{ ...opened('a', 'ab 1'), color: 'red' },
				{ ...opened('b', 'a much longer name 2'), color: 'green', tag: 'tag' },
				{ ...opened('c', 'mid name 3'), color: 'blue', tag: 'a longer tag' },
				// **印の無い行も、名前は同じ所から始まる**（並びに 1 件でも印があるとき）。
				opened('d', 'plain 4')
			],
			active: 'a'
		},
		console_holder: { holder: null, connection: null },
		console_list: [],
		connections_list: []
	});
	await page.setViewportSize({ width: 1100, height: 700 });
	await page.goto('/');
	await page.getByRole('button', { name: /端末|Console/, exact: false }).first().click();
	const picks = page.locator('.rail.vertical .pick');
	await expect(picks).toHaveCount(4);
	const whoLefts = await picks.evaluateAll((all) =>
		all.map((pick) => Math.round(pick.querySelector('.who')!.getBoundingClientRect().left))
	);
	expect(new Set(whoLefts).size, `名前の書き出しがずれている: ${whoLefts}`).toBe(1);
	const rows = await picks.evaluateAll((all) =>
		all.filter((pick) => pick.querySelector('.mark-bar')).map((pick) => {
			const bar = pick.querySelector('.mark-bar')!.getBoundingClientRect();
			const who = pick.querySelector('.who')!.getBoundingClientRect();
			return { barW: Math.round(bar.width), barH: Math.round(bar.height), whoLeft: Math.round(who.left) };
		})
	);
	const first = rows[0];
	for (const row of rows) {
		expect(row.barW, '色の棒の幅が行ごとに違う').toBe(first.barW);
		expect(row.barH, '色の棒の高さが行ごとに違う').toBe(first.barH);
		expect(row.whoLeft, '名前の書き出しが行ごとにずれている').toBe(first.whoLeft);
	}
	expect(first.barW, '色の棒が大きすぎる（名前の場所を食っている）').toBeLessThanOrEqual(12);
});
