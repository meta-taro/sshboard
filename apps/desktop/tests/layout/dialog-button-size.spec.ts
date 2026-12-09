import { expect, test } from '@playwright/test';

import { fakeTauri, opened } from './fake-tauri';

/**
 * **メニューから開く窓の釦は、押しやすい大きさがある**（2026-12-04・オーナーの指摘）。
 *
 * > 「sshboard について」の釦が小さい。解像度のせい？
 *
 * 解像度ではありませんでした。その窓だけ**釦に形を付け忘れていて**、
 * ブラウザの既定（高さ 21px）のまま出ていました。ほかの窓は 30px です。
 *
 * メニューの「このアプリ」から開ける窓を**全部**開け、中の釦の高さを測ります。
 * 窓を足したときに付け忘れても、ここで落ちます。
 */
const MIN_HEIGHT = 28;

test('every dialog opened from the menu has buttons tall enough to press', async ({ page }) => {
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
	await page.goto('/');
	await page.locator('button.brand').click();
	const group = page
		.locator('.view-menu .view-row')
		.filter({ hasText: /This app|このアプリ/ })
		.locator('button');
	const names = (await group.allTextContents()).map((name) => name.trim());
	expect(names.length, 'メニューの「このアプリ」に項目が無い').toBeGreaterThan(5);

	const tooSmall: string[] = [];
	let measured = 0;
	for (const name of names) {
		await page.goto('/');
		await page.locator('button.brand').click();
		await page.locator('.view-menu .view-row button', { hasText: name }).first().click();
		const dialog = page.locator('[role="dialog"], [role="alertdialog"]').first();
		// 窓ではなく欄を開く項目もある（ログなど）。**窓が出たものだけ測る。**
		const shown = await dialog
			.waitFor({ timeout: 3000 })
			.then(() => true)
			.catch(() => false);
		if (!shown) continue;
		measured += 1;
		const small = await dialog.evaluate((root, min) =>
			[...root.querySelectorAll('button')]
				.filter((button) => (button as HTMLElement).offsetParent !== null)
				.map((button) => ({
					label: (button.textContent ?? '').trim(),
					height: Math.round(button.getBoundingClientRect().height)
				}))
				.filter((button) => button.height < min)
				.map((button) => `${button.label}（${button.height}px）`),
			MIN_HEIGHT
		);
		for (const button of small) tooSmall.push(`${name} の ${button}`);
	}

	expect(measured, '窓を 1 つも測れていない').toBeGreaterThan(5);
	expect(tooSmall, `押しにくい釦があります（${MIN_HEIGHT}px 未満）`).toEqual([]);
});
