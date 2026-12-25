import { expect, test, type Page } from '@playwright/test';

import { fakeTauri, opened } from './fake-tauri';

/**
 * **メニューから開く窓は、キーボードだけで入って、出られる**（2026-12-18・アクセシビリティ）。
 *
 * マウスを使わない人にとって、窓が開いても焦点が裏に残ると、窓があることすら分かりません。
 * Tab で裏の画面へ抜けると、見えない釦を押してしまいます。
 *
 * 窓ごとに 3 つを測ります。
 * 1. 開いたら、焦点が窓の中に在る
 * 2. Tab を何度押しても、焦点は窓の中を回る（裏へ抜けない）
 * 3. Esc で閉じる
 */
const TABS = 12;

async function openMenu(page: Page): Promise<void> {
	await page.goto('/');
	await page.locator('button.brand').click();
}

test('every dialog opened from the menu keeps the keyboard inside and closes on Escape', async ({
	page
}) => {
	// 窓を 1 つずつ開いて Tab を何度も押すので、1 本で 30 秒の既定を使い切る。ほかの試験と並ぶと超える。
	test.setTimeout(90_000);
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
	await openMenu(page);
	const names = (
		await page
			.locator('.view-menu .view-row')
			.filter({ hasText: /This app|このアプリ/ })
			.locator('button')
			.allTextContents()
	).map((name) => name.trim());

	const problems: string[] = [];
	let measured = 0;
	for (const name of names) {
		await openMenu(page);
		await page.locator('.view-menu .view-row button', { hasText: name }).first().click();
		const dialog = page.locator('[role="dialog"], [role="alertdialog"]').first();
		const shown = await dialog
			.waitFor({ timeout: 3000 })
			.then(() => true)
			.catch(() => false);
		if (!shown) continue;
		measured += 1;
		await page.waitForTimeout(100);

		const inside = () => dialog.evaluate((root) => root.contains(document.activeElement));
		if (!(await inside())) problems.push(`${name}：開いても焦点が窓の外に在る`);

		for (let n = 0; n < TABS; n += 1) {
			await page.keyboard.press('Tab');
			if (!(await inside())) {
				problems.push(`${name}：Tab を ${n + 1} 回押すと、焦点が窓の外へ抜ける`);
				break;
			}
		}

		await page.keyboard.press('Escape');
		const closed = await dialog
			.waitFor({ state: 'detached', timeout: 2000 })
			.then(() => true)
			.catch(() => false);
		if (!closed) problems.push(`${name}：Esc で閉じない`);
	}

	expect(measured, '窓を 1 つも測れていない').toBeGreaterThan(5);
	expect(problems, problems.join('\n')).toEqual([]);
});
