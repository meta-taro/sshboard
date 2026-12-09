import { expect, test, type Page } from '@playwright/test';

import { calledWith, fakeTauri, opened } from './fake-tauri';

/**
 * **出先の許可の窓に、用途ごとの 2 つの項目が、取り違えない形で並ぶこと。**
 *
 * 6 桁は用途ごとに別です（走らせる許可・新しい操作の登録）。人は認証アプリでの名前で
 * 2 つを見分け、どちらの数字を読むかを選びます。画面でも、
 *
 * - 2 つの項目が**どちらも窓の中に見えていて**、重ならない
 * - それぞれに、認証アプリでの名前が**同じ文字で**出ている
 * - 片方の釦は、その用途だけを実行体へ送る
 * - QR を出している間、**どちらの用途の QR か**が QR より上に読める
 *
 * **接続先は架空**（`test-a`）。QR は試験用の絵で、種ではありません。
 * `SSHBOARD_SHOTS` に置き場所を渡すと、目で見るための写真も残します（合否には使いません）。
 */
const ON = 'test-a';
const SHOTS = (globalThis as { process?: { env: Record<string, string | undefined> } }).process
	?.env.SSHBOARD_SHOTS;

/** 試験用の絵。**本物の QR ではなく、種も入っていません。** */
const FAKE_QR =
	'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#fff"/>' +
	'<path d="M1 1h3v3h-3zM6 1h3v3h-3zM1 6h3v3h-3zM5 5h1v1h-1zM7 6h2v1h-2zM6 8h1v1h-1z" fill="#000"/></svg>';

function entries(run: boolean, register: boolean) {
	return [
		{ purpose: 'run', label: 'sshboard', paired: run },
		{ purpose: 'register', label: 'sshboard-register', paired: register }
	];
}

async function shot(page: Page, name: string, browser: string): Promise<void> {
	if (!SHOTS || browser !== 'chromium') return;
	await page.screenshot({ path: `${SHOTS}/${name}.png` });
}

async function openDialog(page: Page, replies: Record<string, unknown>) {
	await page.addInitScript(() => {
		try {
			localStorage.setItem('sshboard-locale', 'ja');
			localStorage.setItem('sshboard-theme', 'light');
		} catch {
			// 保存できなくても既定で測れる。
		}
	});
	await fakeTauri(page, {
		connections_list: [],
		session_status: { open: [opened(ON, ON)], active: ON },
		operation_proposal: null,
		check_proposal: null,
		standing_list: [],
		...replies
	});
	await page.setViewportSize({ width: 1300, height: 800 });
	await page.goto('/');
	await page.locator('button.brand').click();
	await page.locator('.view-menu .view-row button', { hasText: '出先の許可' }).first().click();
	const dialog = page.getByRole('dialog', { name: '出先の許可' });
	await expect(dialog).toBeVisible();
	return dialog;
}

test('both purposes are listed inside the dialog, each with its name in the app', async ({
	page,
	browserName
}) => {
	const dialog = await openDialog(page, { remote_status: entries(true, false) });
	const run = dialog.locator('[data-purpose="run"]');
	const register = dialog.locator('[data-purpose="register"]');
	await expect(run.locator('code')).toHaveText('sshboard');
	await expect(register.locator('code')).toHaveText('sshboard-register');
	await expect(run).toContainText('登録済み');
	await expect(register).toContainText('未登録');

	const frame = await dialog.boundingBox();
	const first = await run.boundingBox();
	const second = await register.boundingBox();
	if (!frame || !first || !second) throw new Error('測れない');
	// **重ならない・窓からはみ出さない・画面に収まる。**
	expect(second.y, '2 つの項目が重なっている').toBeGreaterThanOrEqual(first.y + first.height);
	for (const box of [first, second]) {
		expect(box.x, '窓の左へはみ出している').toBeGreaterThanOrEqual(frame.x);
		expect(box.x + box.width, '窓の右へはみ出している').toBeLessThanOrEqual(
			frame.x + frame.width + 0.5
		);
	}
	expect(frame.y + frame.height, '窓が画面の下へはみ出している').toBeLessThanOrEqual(800);
	const scrolls = await dialog.evaluate((node) => node.scrollHeight > node.clientHeight + 1);
	expect(scrolls, '1300×800 で、窓の中を送らないと 2 つ目が読めない').toBe(false);
	await shot(page, 'd1-remote-two-purposes', browserName);
});

test('starting the register entry asks only for that purpose and names it above the code', async ({
	page,
	browserName
}) => {
	const dialog = await openDialog(page, {
		remote_status: entries(true, false),
		remote_begin: {
			purpose: 'register',
			label: 'sshboard-register',
			qrSvg: FAKE_QR,
			manual: 'TEST TEST TEST TEST TEST TEST TEST TEST'
		}
	});
	await dialog.locator('[data-purpose="register"]').getByRole('button').click();

	const began = await calledWith(page, 'remote_begin');
	expect(began.map((call) => call.args)).toEqual([{ purpose: 'register' }]);

	const which = dialog.locator('.which');
	await expect(which).toContainText('新しい操作の登録');
	await expect(which.locator('code')).toHaveText('sshboard-register');
	const named = await which.boundingBox();
	const code = await dialog.locator('.qr').boundingBox();
	if (!named || !code) throw new Error('測れない');
	expect(named.y + named.height, '用途の名前が QR より下にある').toBeLessThanOrEqual(code.y);
	const frame = await dialog.boundingBox();
	expect((frame?.y ?? 0) + (frame?.height ?? 0), '窓が画面の下へはみ出している').toBeLessThanOrEqual(
		800
	);
	await shot(page, 'd2-remote-register-pairing', browserName);
});
