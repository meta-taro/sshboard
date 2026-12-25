import { expect, test } from '@playwright/test';

import { lookFindings } from './look';
import { stage } from './scenes';

/**
 * **許した場所の中のリンクの一覧が、狭い窓と大きな字でも崩れない**（2026-12-24）。
 *
 * パスは長く、言語によって「外へ出る」の文も長い。いちばん狭い窓と 200% の字で、
 * 行が窓の外へ出ないこと・外へ出るリンクが字で言われていることを見ます（接続先は架空）。
 */
const LONG = '/srv/app/releases/2026-12-24T13-30-00-build-with-a-very-long-name';
const FOUND = {
	links: [
		{ path: `${LONG}/current`, spelled: '../shared', lands: 'inside', real: '/srv/app/shared' },
		{ path: `${LONG}/logs`, spelled: '/var/log/app', lands: 'outside', real: '/var/log/app' },
		{ path: '/srv/app/gone', spelled: '/nope', lands: 'nowhere', real: null }
	],
	cutShort: true
};

// Linux の CI の書体は mac より字の幅が広く、mac では出ない崩れが出た。字の間を広げてその幅を真似る。
const WIDE_TYPE = '* { letter-spacing: 0.08em !important; }';

for (const locale of ['ja', 'de'] as const) for (const size of ['normal', 'xxlarge'] as const) for (const wide of [false, true]) {
	test(`the link list fits · ${locale} · ${size} text${wide ? ' · wide type' : ''} · 860×600`, async ({ page }) => {
		// Linux は本物の書体がすでに広く、その上へ広げると、どの機械にも無い幅を測ることになる。
		// 試験の WebKit はどの機械でも mac を名乗るので、ブラウザでなく試験を走らせている側に聞く。
		const onLinux = (globalThis as { process?: { platform?: string } }).process?.platform === 'linux';
		test.skip(wide && onLinux, 'Linux では本物の書体の幅で、上の広げない方が測る');
		await page.addInitScript((s) => {
			try {
				localStorage.setItem('sshboard-text-size', s);
			} catch {
				// 保存できなければ下で属性を直に当てる。
			}
		}, size);
		await stage(page, 'busy', { locale, theme: 'light', width: 860, height: 600 }, {
			remote_fence_links: FOUND
		});
		await page.evaluate((s) => document.documentElement.setAttribute('data-text-size', s), size);
		if (wide) await page.addStyleTag({ content: WIDE_TYPE });
		await page.locator('nav.tabs button').first().click({ timeout: 5000 });
		// **人と同じに押す。**200% の狭い窓で一覧が潰れ、押せなかった（2026-12-24）。
		await page.locator('button:has(.row-name)', { hasText: 'kingdom 001' }).click({ timeout: 5000 });
		const check = page.locator('.fence-links .head button');
		await check.scrollIntoViewIfNeeded({ timeout: 5000 });
		await check.click({ timeout: 5000 });
		await expect(page.locator('.fence-links li')).toHaveCount(3);

		const outside = page.locator('.fence-links li.outside');
		await expect(outside).toHaveCount(1);
		await outside.scrollIntoViewIfNeeded({ timeout: 5000 });
		const problems = await lookFindings(page);
		expect(problems, problems.join('\n')).toEqual([]);
	});
}
