import { expect, test, type Locator, type Page } from '@playwright/test';

import { emitEvent, fakeTauri, opened } from './fake-tauri';

/**
 * **許可の窓の釦は、ホバーしても字が読める**（2026-12-02・オーナーの指摘）。
 *
 * > ［外すまで許可する］をホバーすると、背景と同化する。
 *
 * ホバーの規則（`:hover:not(:disabled)`）が主の釦（`.cta`）より強く効き、地だけが
 * 淡い色に替わって、白い字が消えていました。**押す直前に読めなくなる釦**は、
 * 何を押したのか分からない同意を作ります。
 *
 * 字と地のコントラストを、ホバーした状態で、明暗どちらの画面でも測ります。
 */
const MIN_CONTRAST = 4.5;

type Rgba = [number, number, number, number];

async function open(page: Page, colorScheme: 'light' | 'dark') {
	await page.emulateMedia({ colorScheme });
	await page.addInitScript(() => {
		try {
			localStorage.setItem('sshboard-locale', 'ja');
		} catch {
			// 保存できなくても既定の言語で測れる。
		}
	});
	await fakeTauri(page, {
		session_status: { open: [opened('web-01', 'Web server')], active: 'web-01' },
		operation_proposal: null,
		check_proposal: null
	});
	await page.setViewportSize({ width: 1100, height: 700 });
	await page.goto('/');
}

/** 釦の字の色と、透けた地を重ねきった色を返す（ページの中で計算する）。 */
async function colorsOf(button: Locator): Promise<{ fg: Rgba; bg: Rgba }> {
	return button.evaluate((el) => {
		const parse = (value: string): [number, number, number, number] => {
			const nums = value.match(/[\d.]+/g)?.map(Number) ?? [0, 0, 0, 0];
			return [nums[0] ?? 0, nums[1] ?? 0, nums[2] ?? 0, nums[3] ?? 1];
		};
		const over = (
			top: [number, number, number, number],
			under: [number, number, number, number]
		): [number, number, number, number] => {
			const a = top[3];
			return [
				top[0] * a + under[0] * (1 - a),
				top[1] * a + under[1] * (1 - a),
				top[2] * a + under[2] * (1 - a),
				1
			];
		};
		const layers: [number, number, number, number][] = [];
		for (let node: Element | null = el; node; node = node.parentElement) {
			const layer = parse(getComputedStyle(node).backgroundColor);
			if (layer[3] > 0) layers.push(layer);
			if (layer[3] >= 1) break;
		}
		const bg = layers.reduceRight<[number, number, number, number]>(
			(under, top) => over(top, under),
			[255, 255, 255, 1]
		);
		return { fg: parse(getComputedStyle(el).color), bg };
	});
}

function luminance([r, g, b]: Rgba): number {
	const channel = (c: number) => {
		const s = c / 255;
		return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
	};
	return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
}

function contrast(a: Rgba, b: Rgba): number {
	const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
	return (hi + 0.05) / (lo + 0.05);
}

async function expectHoverReadable(page: Page, role: 'alertdialog' | 'dialog' = 'alertdialog') {
	const dialog = page.getByRole(role);
	await expect(dialog).toBeVisible();
	const buttons = dialog.locator('.actions button');
	const count = await buttons.count();
	expect(count).toBeGreaterThan(0);
	for (let n = 0; n < count; n++) {
		const button = buttons.nth(n);
		const label = (await button.textContent())?.trim();
		await button.hover();
		const { fg, bg } = await colorsOf(button);
		const ratio = contrast(fg, bg);
		expect(ratio, `［${label}］をホバーすると字が地に溶ける（${ratio.toFixed(2)}:1）`).toBeGreaterThanOrEqual(
			MIN_CONTRAST
		);
	}
}

for (const scheme of ['light', 'dark'] as const) {
	test(`operation approval buttons stay readable on hover (${scheme})`, async ({ page }) => {
		await open(page, scheme);
		await emitEvent(page, 'operation://request', {
			id: 'reload-nginx',
			runs: 'sudo systemctl reload nginx',
			needsSecret: false,
			connection: 'web-01'
		});
		await expectHoverReadable(page);
	});

	test(`console approval buttons stay readable on hover (${scheme})`, async ({ page }) => {
		await open(page, scheme);
		await emitEvent(page, 'console://request', 'ai');
		await expectHoverReadable(page);
	});

	test(`host key approval buttons stay readable on hover (${scheme})`, async ({ page }) => {
		await open(page, scheme);
		await emitEvent(page, 'host-key://request', {
			id: 'web-01',
			algorithm: 'ssh-ed25519',
			fingerprint: 'SHA256:AAAAexampleexampleexampleexampleexample',
			expected: null
		});
		await expectHoverReadable(page);
	});

	// **AI が出した案の窓も同じ。**主の釦（登録する・保存する）は別の規則で塗っています。
	test(`operation proposal buttons stay readable on hover (${scheme})`, async ({ page }) => {
		await open(page, scheme);
		await emitEvent(page, 'operation://proposal', {
			id: 'reload-nginx',
			run: 'sudo systemctl reload nginx',
			description: '設定を読み直す',
			maxPerHour: 3
		});
		await expectHoverReadable(page, 'dialog');
	});

	test(`check proposal buttons stay readable on hover (${scheme})`, async ({ page }) => {
		await open(page, scheme);
		await emitEvent(page, 'check://proposal', {
			id: 'daily',
			description: '毎朝の点検',
			step: [{ readonly: 'uptime' }]
		});
		await expectHoverReadable(page, 'dialog');
	});
}
