import { expect, test, type Page } from '@playwright/test';

import { calledWith, emitEvent, fakeTauri, opened, setReply } from './fake-tauri';

/**
 * **「保存したパスワードを使ってよいか」の窓が、読めて、押せて、押し間違えないこと。**
 *
 * AI は中身を読みません。実行体が AI の握る端末へ直接打つ前に、人がここで確かめます。
 *
 * - 題・接続の名前・端末の番号が窓の中に見えている。釦は 2 つとも窓の中にあり、重ならない
 * - 窓は画面（1300×800 と、狭い 860×600）に収まる
 * - 焦点は「使わない」。Enter では使われない
 * - 閉じているときは解錠の欄が出て、［使う］は押せない。窓はそれでも画面に収まる
 * - **伏せて撮るあいだ、接続の名前・端末の行・解錠の欄は見えない**
 * - 出先の許可の窓に、用途の 3 つ目（保存したパスワード）が並ぶ
 *
 * **接続先も項目も架空です。**`SSHBOARD_SHOTS` に置き場所を渡すと、目で見るための写真も残します
 * （合否には使いません）。
 */
const ON = 'test-a';
const NAME = 'テスト用サーバー A';
const SHOTS = (globalThis as { process?: { env: Record<string, string | undefined> } }).process
	?.env.SSHBOARD_SHOTS;

const INTO_CONSOLE = {
	askId: 4,
	title: 'ステージングの DB（架空）',
	target: 'console',
	connection: ON,
	console: 3,
	operation: null,
	runs: null,
	submit: true,
	lastLine: 'Enter password:'
};

const INTO_OPERATION = {
	askId: 5,
	title: 'ステージングの DB（架空）',
	target: 'operation',
	connection: ON,
	console: null,
	operation: 'restart-web',
	runs: 'sudo -S systemctl restart web',
	submit: false,
	lastLine: null
};

function status(unlocked: boolean) {
	return {
		unlocked,
		biometric: false,
		masterPassword: true,
		totp: true,
		hasFactor: true,
		masterPasswordStored: true,
		relockAfterSecs: 300
	};
}

async function shot(page: Page, name: string, browser: string): Promise<void> {
	if (!SHOTS || browser !== 'chromium') return;
	await page.screenshot({ path: `${SHOTS}/${name}.png` });
}

async function openApp(
	page: Page,
	size: { width: number; height: number },
	replies: Record<string, unknown>
) {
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
		session_status: { open: [opened(ON, NAME)], active: ON },
		operation_proposal: null,
		check_proposal: null,
		standing_list: [],
		...replies
	});
	await page.setViewportSize(size);
	await page.goto('/');
}

async function asked(
	page: Page,
	size: { width: number; height: number },
	ask: Record<string, unknown>,
	unlocked: boolean
) {
	await openApp(page, size, { saved_login_request: ask, vault_status: status(unlocked) });
	const dialog = page.getByRole('alertdialog', { name: 'AI が保存したパスワードを使いたいと言っています' });
	await expect(dialog).toBeVisible();
	return dialog;
}

for (const size of [
	{ width: 1300, height: 800 },
	{ width: 860, height: 600 }
]) {
	test(`the question fits the window and both answers are inside it (${size.width}px)`, async ({
		page,
		browserName
	}) => {
		const dialog = await asked(page, size, INTO_CONSOLE, true);
		await expect(dialog).toContainText('ステージングの DB（架空）');
		await expect(dialog).toContainText(NAME);
		await expect(dialog).toContainText('端末 #3');
		await expect(dialog).toContainText('Enter password:');

		const frame = await dialog.boundingBox();
		const deny = await dialog.getByRole('button', { name: '使わない' }).boundingBox();
		const use = await dialog.getByRole('button', { name: '使う', exact: true }).boundingBox();
		if (!frame || !deny || !use) throw new Error('測れない');
		expect(frame.y, '窓が画面の上へはみ出している').toBeGreaterThanOrEqual(0);
		expect(frame.y + frame.height, '窓が画面の下へはみ出している').toBeLessThanOrEqual(
			size.height
		);
		for (const box of [deny, use]) {
			expect(box.x, '釦が窓の左へはみ出している').toBeGreaterThanOrEqual(frame.x);
			expect(box.x + box.width, '釦が窓の右へはみ出している').toBeLessThanOrEqual(
				frame.x + frame.width + 0.5
			);
			expect(box.y + box.height, '釦が窓の下へはみ出している').toBeLessThanOrEqual(
				frame.y + frame.height + 0.5
			);
			expect(box.height, '釦が低すぎて押しにくい').toBeGreaterThanOrEqual(40);
		}
		expect(deny.x + deny.width, '2 つの釦が重なっている').toBeLessThanOrEqual(use.x);
		const sideways = await dialog.evaluate((node) => node.scrollWidth > node.clientWidth + 1);
		expect(sideways, '窓の中が横へはみ出している').toBe(false);
		if (size.width === 1300) await shot(page, 'e1-saved-login-console', browserName);
	});
}

test('the keyboard starts on the refusing button, and Enter does not use the password', async ({
	page
}) => {
	const dialog = await asked(page, { width: 1300, height: 800 }, INTO_CONSOLE, true);
	await expect(dialog.getByRole('button', { name: '使わない' })).toBeFocused();

	await page.keyboard.press('Enter');

	const answers = await calledWith(page, 'saved_login_answer');
	expect(answers.map((call) => call.args)).toEqual([{ askId: 4, allow: false }]);
});

test('pressing use sends one yes, and the question comes down when the engine says so', async ({
	page
}) => {
	const dialog = await asked(page, { width: 1300, height: 800 }, INTO_CONSOLE, true);

	await dialog.getByRole('button', { name: '使う', exact: true }).click();
	const answers = await calledWith(page, 'saved_login_answer');
	expect(answers.map((call) => call.args)).toEqual([{ askId: 4, allow: true }]);

	await emitEvent(page, 'saved-login://request', null);
	await expect(dialog).toBeHidden();
});

test('while the vault is locked the unlock fields are shown and use cannot be pressed', async ({
	page,
	browserName
}) => {
	const size = { width: 1300, height: 800 };
	const dialog = await asked(page, size, INTO_CONSOLE, false);
	await expect(dialog).toContainText('パスワード管理が閉じています');
	await expect(dialog.getByRole('button', { name: '使う', exact: true })).toBeDisabled();
	await expect(dialog.locator('input[type="password"]')).toBeVisible();

	const frame = await dialog.boundingBox();
	if (!frame) throw new Error('測れない');
	expect(frame.y + frame.height, '窓が画面の下へはみ出している').toBeLessThanOrEqual(size.height);
	// **答える釦は、窓の中を送らなくても見えている。**
	const deny = await dialog.getByRole('button', { name: '使わない' }).boundingBox();
	if (!deny) throw new Error('測れない');
	expect(deny.y + deny.height, '［使わない］が画面の外にある').toBeLessThanOrEqual(size.height);
	await shot(page, 'e2-saved-login-locked', browserName);

	// 人がその場で開ける。開いたら、［使う］が押せる。
	await setReply(page, 'vault_status', status(true));
	await dialog.locator('input[type="password"]').fill('not-a-real-master');
	await dialog.locator('input.vault-code').fill('000000');
	await dialog.locator('form button[type="submit"]').click();
	await expect(dialog.getByRole('button', { name: '使う', exact: true })).toBeEnabled();
	await expect(dialog.locator('input')).toHaveCount(0);
});

test('for an operation it shows what runs and that using it allows that run', async ({
	page,
	browserName
}) => {
	const dialog = await asked(page, { width: 1300, height: 800 }, INTO_OPERATION, true);
	await expect(dialog).toContainText('restart-web');
	await expect(dialog).toContainText('sudo -S systemctl restart web');
	await expect(dialog).toContainText('この 1 回の実行も許可します');
	await shot(page, 'e3-saved-login-operation', browserName);
});

test('in a redacted capture the connection, the console line and the unlock fields are hidden', async ({
	page
}) => {
	const dialog = await asked(page, { width: 1300, height: 800 }, INTO_CONSOLE, false);
	await dialog.locator('input[type="password"]').fill('not-a-real-master');

	// 実行体は、撮る前に画面へ「伏せて」と伝えます（`data-redact`）。
	await page.evaluate(() => document.documentElement.setAttribute('data-redact', 'on'));

	const colours = await dialog.evaluate((node) => {
		const colour = (selector: string) => {
			const found = node.querySelector(selector);
			return found ? getComputedStyle(found).color : 'missing';
		};
		return {
			connection: colour('strong[data-secret]'),
			line: colour('pre[data-secret]'),
			field: colour('input[type="password"]')
		};
	});
	for (const [what, colour] of Object.entries(colours)) {
		expect(colour, `${what} が伏せられていない`).toMatch(/rgba\(0, 0, 0, 0\)|transparent/);
	}
});

test('the away dialog lists the saved-password purpose as a third entry that fits', async ({
	page,
	browserName
}) => {
	await openApp(page, { width: 1300, height: 800 }, {
		saved_login_request: null,
		remote_status: [
			{ purpose: 'run', label: 'sshboard', paired: true },
			{ purpose: 'register', label: 'sshboard-register', paired: true },
			{ purpose: 'password', label: 'sshboard-password', paired: false }
		]
	});
	await page.locator('button.brand').click();
	await page.locator('.view-menu .view-row button', { hasText: '出先の許可' }).first().click();
	const dialog = page.getByRole('dialog', { name: '出先の許可' });
	await expect(dialog).toBeVisible();

	const password = dialog.locator('[data-purpose="password"]');
	await expect(password.locator('code')).toHaveText('sshboard-password');
	await expect(password).toContainText('保存したパスワードを使う許可');
	await expect(password).toContainText('未登録');
	await expect(dialog).toContainText('この 3 つは別の 6 桁です');

	const frame = await dialog.boundingBox();
	const boxes = [];
	for (const purpose of ['run', 'register', 'password']) {
		const box = await dialog.locator(`[data-purpose="${purpose}"]`).boundingBox();
		if (!box) throw new Error(`${purpose} が測れない`);
		boxes.push(box);
	}
	if (!frame) throw new Error('測れない');
	for (let n = 1; n < boxes.length; n += 1) {
		expect(boxes[n].y, '項目が重なっている').toBeGreaterThanOrEqual(
			boxes[n - 1].y + boxes[n - 1].height
		);
	}
	expect(frame.y + frame.height, '窓が画面の下へはみ出している').toBeLessThanOrEqual(800);
	await shot(page, 'e4-remote-three-purposes', browserName);

	// その項目の釦は、その用途だけを実行体へ送る。
	await password.getByRole('button').click();
	const began = await calledWith(page, 'remote_begin');
	expect(began.map((call) => call.args)).toEqual([{ purpose: 'password' }]);
});
