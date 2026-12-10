import { expect, test, type Page } from '@playwright/test';

import { calledWith, emitEvent, fakeTauri } from './fake-tauri';
import { lookFindings } from './look';

/**
 * **パスワードの面が、広い窓でも狭い窓でも崩れず、撮影には写らないこと。**
 *
 * - 入口・一覧・足す欄・解錠の設定・最初の設定の 5 つの姿で、見栄えの物差し（`look.ts`）を当てる
 * - 釦が窓の中に見えていて、横へはみ出さない（1300px と、狭い 860px）
 * - **伏せているあいだ、面の中身は 1 つも見えない**（撮影はこの状態で行われます）
 * - 面を出す前に実行体へ伝え、離れたら戻す
 *
 * **出てくる項目は、どれも架空です**（`example.invalid`）。QR は試験用の絵で、種ではありません。
 * `SSHBOARD_SHOTS` に置き場所を渡すと、目で見るための写真も残します（合否には使いません）。
 */
const SHOTS = (globalThis as { process?: { env: Record<string, string | undefined> } }).process
	?.env.SSHBOARD_SHOTS;

const SIZES = [
	{ width: 1300, height: 800 },
	{ width: 860, height: 600 }
] as const;

/** 試験用の絵。**本物の QR ではなく、種も入っていません。** */
const FAKE_QR =
	'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#fff"/>' +
	'<path d="M1 1h3v3h-3zM6 1h3v3h-3zM1 6h3v3h-3zM5 5h1v1h-1zM7 6h2v1h-2zM6 8h1v1h-1z" fill="#000"/></svg>';

const ENTRIES = [
	['買い物サイト', 'demo-user', 'https://shop.example.invalid'],
	['銀行（架空）', 'someone', 'https://bank.example.invalid'],
	['メール', 'demo-user@example.invalid', 'https://mail.example.invalid'],
	['とても長い題の項目 — 社内の経費精算と出張申請と備品購入のための入口', 'a-rather-long-username-for-testing', 'https://expenses.example.invalid/a/very/long/path/that/keeps/going/and/going'],
	['動画配信', 'family', ''],
	['図書館', '', 'https://library.example.invalid'],
	['電気', 'demo-user', 'https://power.example.invalid'],
	['水道', 'demo-user', 'https://water.example.invalid']
].map(([title, username, url], n) => ({ id: `e${n}`, title, username, url, note: '' }));

function status(over: Record<string, unknown> = {}) {
	return {
		unlocked: true,
		biometric: false,
		masterPassword: true,
		totp: false,
		hasFactor: true,
		masterPasswordStored: true,
		relockAfterSecs: 300,
		...over
	};
}

async function openPasswords(
	page: Page,
	size: { width: number; height: number },
	vault: Record<string, unknown>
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
		session_status: { open: [], active: null },
		vault_biometric_available: { available: true, reason: null },
		vault_entries: ENTRIES,
		vault_reveal: 'sample-password-not-real',
		vault_copy_password: 30,
		vault_totp_begin: { label: 'sshboard-passwords', qrSvg: FAKE_QR, manual: 'TEST TEST TEST TEST' },
		...vault
	});
	await page.setViewportSize(size);
	await page.goto('/');
	await page.locator('nav.tabs button', { hasText: 'パスワード' }).click();
	const panel = page.locator('section.vault');
	await expect(panel).toBeVisible();
	return panel;
}

async function shot(page: Page, name: string, width: number, browser: string): Promise<void> {
	if (!SHOTS || browser !== 'chromium' || width !== 1300) return;
	await page.screenshot({ path: `${SHOTS}/${name}.png` });
}

/** 見栄えの物差しと、「釦が窓の中に見えている」。 */
async function expectTidy(page: Page, size: { width: number; height: number }) {
	// 釦の出入りが落ち着くのを待つ。
	await page.waitForTimeout(150);
	expect(await lookFindings(page)).toEqual([]);
	const outside = await page.evaluate((width) => {
		const scroller = document.querySelector('.vault-body')!.getBoundingClientRect();
		return [...document.querySelectorAll('section.vault button, section.vault input')]
			.map((el) => ({ text: (el.textContent ?? '').trim().slice(0, 20), r: el.getBoundingClientRect() }))
			.filter(({ r }) => r.width > 0 && (r.left < scroller.left - 1 || r.right > width + 1))
			.map(({ text }) => text);
	}, size.width);
	expect(outside, '横へはみ出した釦・欄がある').toEqual([]);
	const sideways = await page.evaluate(() => {
		const body = document.querySelector('.vault-body')!;
		return body.scrollWidth > body.clientWidth + 1;
	});
	expect(sideways, '面の中に横スクロールが出ている').toBe(false);
}

for (const size of SIZES) {
	test.describe(`${size.width}×${size.height}`, () => {
		test('locked: only the factors in use are asked for, and the button is in view', async ({
			page,
			browserName
		}) => {
			const panel = await openPasswords(page, size, {
				vault_status: status({ unlocked: false, totp: true })
			});

			await expect(panel.getByLabel('マスターパスワード')).toBeVisible();
			await expect(panel.getByLabel('認証アプリの 6 桁')).toBeVisible();
			await expect(panel.getByRole('button', { name: '解錠する' })).toBeInViewport();
			await expect(panel.getByText('買い物サイト')).toHaveCount(0);
			await expectTidy(page, size);
			await shot(page, 'c1-locked', size.width, browserName);
		});

		test('unlocked list: every row keeps its buttons inside the window', async ({
			page,
			browserName
		}) => {
			const panel = await openPasswords(page, size, { vault_status: status() });

			await expect(panel.locator('.vault-list li')).toHaveCount(ENTRIES.length);
			await expect(panel.getByRole('button', { name: '足す' })).toBeInViewport();
			await expect(panel.getByRole('button', { name: '閉じる' })).toBeInViewport();
			await expect(
				panel.locator('.vault-list li').first().getByRole('button', { name: 'パスワードを写す' })
			).toBeInViewport();
			// **パスワードは、押すまで画面に無い。**
			await expect(panel).not.toContainText('sample-password-not-real');
			await expectTidy(page, size);
			await shot(page, 'c2-list', size.width, browserName);
		});

		test('add form: every field and the Save button fit', async ({ page, browserName }) => {
			const panel = await openPasswords(page, size, { vault_status: status() });
			await panel.getByRole('button', { name: '足す' }).click();

			await panel.getByLabel('題').fill('新しい項目');
			await panel.getByRole('button', { name: '生成' }).click();
			await expect(panel.getByLabel('パスワード', { exact: true })).toHaveValue(/.{20}/);
			const save = panel.getByRole('button', { name: '保存' });
			await save.scrollIntoViewIfNeeded();
			await expect(save).toBeInViewport();
			await expectTidy(page, size);
			await shot(page, 'c3-add-form', size.width, browserName);
		});

		test('settings: warns while biometrics is the only way in', async ({ page, browserName }) => {
			const panel = await openPasswords(page, size, {
				vault_status: status({ biometric: true, masterPassword: false, masterPasswordStored: false })
			});
			await panel.getByRole('button', { name: '解錠の設定' }).click();

			await expect(panel.getByRole('note')).toContainText('生体認証だけ');
			await expect(panel.getByRole('note')).toContainText('マスターパスワード');
			await expect(panel.locator('[data-factor="biometric"]')).toContainText('PIN');
			// 最後の 1 つは外せない。
			await expect(
				panel.locator('[data-factor="biometric"]').getByRole('button', { name: '外す' })
			).toBeDisabled();
			await expectTidy(page, size);
			await shot(page, 'c4-settings-biometric-only', size.width, browserName);
		});

		test('settings: looking for missing logins shows what came back, inside the window', async ({
			page,
			browserName
		}) => {
			const panel = await openPasswords(page, size, {
				vault_status: status(),
				vault_recover_dropped: {
					titles: ['図書館', 'とても長い題の項目 — 社内の経費精算と出張申請と備品購入のための入口'],
					skipped: 1
				}
			});
			await panel.getByRole('button', { name: '解錠の設定' }).click();
			const search = panel.getByRole('button', { name: '見つからない項目を探す' });
			await search.scrollIntoViewIfNeeded();
			await expect(search).toBeInViewport();

			await search.click();

			const result = panel.locator('[data-vault-recover]').getByRole('status');
			await expect(result).toContainText('2 件を一覧へ戻しました');
			await expect(result).toContainText('図書館');
			await expect(result).toContainText('読めない項目が 1 件');
			await result.scrollIntoViewIfNeeded();
			await expect(result).toBeInViewport();
			await expectTidy(page, size);
			await shot(page, 'c7-settings-recover', size.width, browserName);
		});

		test('first run: the three choices and the authenticator code fit', async ({
			page,
			browserName
		}) => {
			const panel = await openPasswords(page, size, {
				vault_status: status({
					unlocked: false,
					hasFactor: false,
					masterPassword: false,
					masterPasswordStored: false
				})
			});

			await expect(panel.getByText('解錠の手段を選ぶ')).toBeVisible();
			await panel.getByRole('button', { name: '生体認証（Touch ID / Windows Hello）' }).click();
			await expect(panel.getByRole('note')).toContainText('生体認証だけ');
			await expectTidy(page, size);
			await shot(page, 'c5-setup-biometric', size.width, browserName);

			await panel.getByRole('button', { name: '認証アプリの 6 桁' }).click();
			await expect(panel.locator('.vault-qr svg')).toBeVisible();
			await expectTidy(page, size);
		});
	});
}

test('nothing inside can be seen while the screen is covered for a capture', async ({ page }) => {
	const panel = await openPasswords(page, SIZES[0], { vault_status: status() });
	await panel.locator('.vault-list li').first().getByRole('button', { name: '表示' }).click();
	await expect(panel.getByText('sample-password-not-real')).toBeVisible();

	// 撮影の前に、実行体が画面へ「伏せろ」と言う。
	await emitEvent(page, 'capture://redact', true);

	await expect(page.locator('html')).toHaveAttribute('data-redact', 'on');
	const visible = await panel.evaluate((root) =>
		[...root.querySelectorAll('*')].filter(
			(el) => el.getBoundingClientRect().width > 0 && getComputedStyle(el).visibility !== 'hidden'
		).length
	);
	expect(visible, '伏せているのに、見えている中身がある').toBe(0);
	const cover = await panel.evaluate((root) => {
		const style = getComputedStyle(root, '::after');
		return { text: style.content, covers: style.position === 'absolute' };
	});
	expect(cover.text).toContain('撮影に写しません');
	expect(cover.covers).toBe(true);
	if (SHOTS) await page.screenshot({ path: `${SHOTS}/c6-covered.png` });

	await emitEvent(page, 'capture://redact', false);
	await expect(panel.getByText('買い物サイト')).toBeVisible();
});

test('the app is told before the screen is shown, and again when the person leaves', async ({
	page
}) => {
	await openPasswords(page, SIZES[0], { vault_status: status() });

	const calls = await page.evaluate(() =>
		(window as unknown as { __fakeCalls: { cmd: string }[] }).__fakeCalls
			.map((call) => call.cmd)
			.filter((cmd) => cmd.startsWith('vault_'))
	);
	expect(calls[0], '面を描く前に、実行体へ伝えていない').toBe('vault_screen');
	expect((await calledWith(page, 'vault_screen')).map((call) => call.args)).toEqual([
		{ shown: true }
	]);

	await page.locator('nav.tabs button').first().click();

	await expect(page.locator('section.vault')).toHaveCount(0);
	await expect
		.poll(async () => (await calledWith(page, 'vault_screen')).map((call) => call.args))
		.toEqual([{ shown: true }, { shown: false }]);
});

test('the tab cannot be pressed by the agent cursor', async ({ page }) => {
	await openPasswords(page, SIZES[0], { vault_status: status() });

	const tab = page.locator('nav.tabs button', { hasText: 'パスワード' });
	await expect(tab).not.toHaveAttribute('data-agent-view');
	await expect(page.locator('nav.tabs button[data-agent-view]')).toHaveCount(5);
});
