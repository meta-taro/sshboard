import { expect, test, type Locator, type Page } from '@playwright/test';

import { emitEvent, fakeTauri, opened } from './fake-tauri';

/**
 * **許可の窓は、読めて押せる大きさにする**（2026-11-26・オーナーの指摘）。
 *
 * > 字が小さくて読めず、ボタンも小さくて押しづらい。
 *
 * 許可の窓は、人が始めていない問いです。**読めない同意は、同意ではありません。**
 * ここだけは他の窓より一回り大きくします（ボタンの高さ 40px 以上・字 15px 以上）。
 */
const MIN_BUTTON_H = 40;
const MIN_BUTTON_FONT = 15;
const MIN_TEXT_FONT = 15;

async function px(locator: Locator, prop: 'height' | 'font-size'): Promise<number> {
	if (prop === 'height') {
		const box = await locator.boundingBox();
		return box?.height ?? 0;
	}
	return locator.evaluate((el) => parseFloat(getComputedStyle(el).fontSize));
}

async function expectReadable(dialog: Locator, textSelector: string) {
	await expect(dialog).toBeVisible();
	const buttons = dialog.locator('.actions button');
	const count = await buttons.count();
	expect(count).toBeGreaterThan(0);
	for (let n = 0; n < count; n++) {
		const button = buttons.nth(n);
		expect(await px(button, 'height'), `button ${n} height`).toBeGreaterThanOrEqual(MIN_BUTTON_H);
		expect(await px(button, 'font-size'), `button ${n} font`).toBeGreaterThanOrEqual(
			MIN_BUTTON_FONT
		);
	}
	const texts = dialog.locator(textSelector);
	const textCount = await texts.count();
	expect(textCount).toBeGreaterThan(0);
	for (let n = 0; n < textCount; n++) {
		expect(await px(texts.nth(n), 'font-size'), `${textSelector} ${n} font`).toBeGreaterThanOrEqual(
			MIN_TEXT_FONT
		);
	}
}

async function open(page: Page) {
	await page.addInitScript(() => {
		try {
			localStorage.setItem('sshboard-locale', 'ja');
		} catch {
			// 保存できなくても既定の言語で測れる。
		}
	});
	await fakeTauri(page, {
		session_status: { open: [opened('web-01', 'Web server')], active: 'web-01' }
	});
	await page.setViewportSize({ width: 1100, height: 700 });
	await page.goto('/');
}

test('the operation approval is large enough to read and press', async ({ page }) => {
	await open(page);
	await emitEvent(page, 'operation://request', {
		id: 'reload-nginx',
		runs: 'sudo systemctl reload nginx',
		needsSecret: false,
		connection: 'web-01'
	});
	await expectReadable(page.getByRole('alertdialog'), 'h2, .lead, .note, .runs');
});

test('the console approval is large enough to read and press', async ({ page }) => {
	await open(page);
	await emitEvent(page, 'console://request', 'ai');
	await expectReadable(page.getByRole('alertdialog'), 'h2, .note');
});

test('the host key approval is large enough to read and press', async ({ page }) => {
	await open(page);
	await emitEvent(page, 'host-key://request', {
		id: 'web-01',
		algorithm: 'ssh-ed25519',
		fingerprint: 'SHA256:AAAAexampleexampleexampleexampleexample',
		expected: null
	});
	await expectReadable(page.getByRole('alertdialog'), 'h2, p');
});

/**
 * **コマンドが長くても、答える釦は画面の中に見える**（2026-12-01・Windows 実機の報告）。
 *
 * > run_operation で頼んだ操作のコマンドが 1 行で約 500 字あり、「許可しますか」の窓が
 * > 画面の下にはみ出して、［許可］のボタンが見えず押せませんでした。
 *
 * 窓は画面に収め、長いコマンドは欄の中でスクロールさせます。**釦は押せる所に在ること**
 * （見えているだけでなく、その点を押すと釦に当たること）を測ります。
 */
const LONG_RUN = `sudo sh -c '${'ログを集めて圧縮し、古いものを消してから再起動する /var/log/app/*.log '.repeat(12)}'`;

for (const size of [
	{ width: 1100, height: 600 },
	{ width: 860, height: 480 }
]) {
	test(`a long command keeps every answer button on screen at ${size.width}x${size.height}`, async ({
		page
	}) => {
		await open(page);
		await page.setViewportSize(size);
		await emitEvent(page, 'operation://request', {
			id: 'long-one',
			runs: LONG_RUN,
			needsSecret: true,
			connection: 'web-01'
		});
		const dialog = page.getByRole('alertdialog');
		await expect(dialog).toBeVisible();
		const buttons = dialog.locator('.actions button');
		const count = await buttons.count();
		expect(count).toBeGreaterThan(1);
		for (let n = 0; n < count; n++) {
			const hit = await buttons.nth(n).evaluate((button) => {
				const box = button.getBoundingClientRect();
				const x = box.left + box.width / 2;
				const y = box.top + box.height / 2;
				const inside = box.top >= 0 && box.bottom <= window.innerHeight;
				const top = document.elementFromPoint(x, y);
				return { inside, reachable: !!top && (top === button || button.contains(top)) };
			});
			expect(hit.inside, `button ${n} は画面の外`).toBe(true);
			expect(hit.reachable, `button ${n} の上に何かが重なって押せない`).toBe(true);
		}
	});
}

/**
 * **許可の窓が出ていても、窓そのものは動かせる・最大化できる**（同じ報告）。
 *
 * 自前のタイトルバー（`decorations: false`）なので、暗幕が上まで覆うと
 * ─ □ × が押せず、窓を大きくして逃げることもできませんでした。
 */
test('the window controls stay pressable while an approval is open', async ({ page }) => {
	await open(page);
	await emitEvent(page, 'operation://request', {
		id: 'reload-nginx',
		runs: 'sudo systemctl reload nginx',
		needsSecret: false,
		connection: 'web-01'
	});
	await expect(page.getByRole('alertdialog')).toBeVisible();
	const blocked = await page.locator('.window-controls .wc').evaluateAll((all) =>
		all.filter((button) => {
			const box = button.getBoundingClientRect();
			const top = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
			return !(top && (top === button || button.contains(top)));
		}).length
	);
	expect(blocked, '窓の操作が暗幕の下に潜っている').toBe(0);
});
