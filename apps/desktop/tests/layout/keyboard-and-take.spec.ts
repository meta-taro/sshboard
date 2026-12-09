import { expect, test, type Page } from '@playwright/test';

import { calledWith, emitEvent, fakeTauri, opened } from './fake-tauri';

/**
 * **キーボードだけで答えられること・番号で取り返せること**を、本物のブラウザで確かめる。
 *
 * jsdom の試験は「焦点を置いた」ことまでしか見られません。ここでは
 * **実際に打ったキーがどこへ入るか**を測ります（焦点が裏に残っていれば、Enter は箱に届かない）。
 *
 * - ファイル 1 つの操作: 名前を変える欄に焦点が入り、Esc で元の釦へ戻る。
 *   消す前の確かめに**フォルダも出る**。場所の欄に打っただけでは宛先が動かない
 * - 確かめの箱: 開いたら焦点は［いいえ］側。Enter を打っても、やったことにならない
 * - 端末の面: 同じ接続に 2 枚あっても、［取り返す］は**その面の番号**で届く
 *
 * **接続先は架空**（`test-a`）。`SSHBOARD_SHOTS` に置き場所を渡すと、目で見るための写真も残します
 * （リポの外へ。写真は試験の合否に使いません）。
 */
const ON = 'test-a';
const FILE = 'report-7.log';
// `node` の型は型検査の設定に入れていないので、環境変数は形を書いて読みます。
const SHOTS = (globalThis as { process?: { env: Record<string, string | undefined> } }).process
	?.env.SSHBOARD_SHOTS;

async function shot(page: Page, name: string, browser: string): Promise<void> {
	if (!SHOTS || browser !== 'chromium') return;
	// 置き場所が無ければ Playwright が作ります。
	await page.screenshot({ path: `${SHOTS}/${name}.png` });
}

function listing() {
	return Array.from({ length: 10 }, (_, n) => ({
		name: n < 3 ? `folder-${n}` : `report-${n}.log`,
		isDir: n < 3,
		size: n * 1234,
		aiWritable: false
	}));
}

async function setup(page: Page, extra: Record<string, unknown> = {}): Promise<void> {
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
		console_list: [],
		transfers_recent: [],
		diagnostics_recent: [],
		local_list_dir: { path: '/home/demo', parent: '/home', entries: [] },
		remote_list_dir: listing(),
		remote_file_mode: '0644',
		...extra
	});
	await page.setViewportSize({ width: 1300, height: 760 });
	await page.goto('/');
	await page.locator('header').first().waitFor();
}

/** いま焦点の在る要素の、読み上げの名前か中の字。 */
function focusedText(page: Page): Promise<string> {
	return page.evaluate(() => {
		const at = document.activeElement as HTMLElement | null;
		return (at?.getAttribute('aria-label') ?? at?.textContent ?? '').trim();
	});
}

test('one file’s actions can be driven from the keyboard, and name the folder', async ({
	page,
	browserName
}) => {
	// Arrange —— /srv/app を開いて、ファイルを 1 つ選ぶ。
	await setup(page);
	await page.locator('nav.tabs [data-agent-view="files"]').click();
	const path = page.locator('[data-side="remote"] input.path');
	await path.fill('/srv/app');
	await path.press('Enter');
	const entry = page.locator(`[data-remote-entry="${FILE}"] button`);
	await entry.click();
	const actions = page.locator('.actions');
	await expect(actions.locator('button')).toHaveCount(3);
	await shot(page, 'a1-file-actions-idle', browserName);

	// 名前を変える —— **欄に焦点が入り、名前が選ばれている**（打てば置き換わる）。
	await actions.getByRole('button', { name: '名前を変える' }).click();
	const rename = actions.getByRole('textbox');
	await expect(rename).toBeFocused();
	expect(
		await rename.evaluate((el: HTMLInputElement) => el.value.slice(el.selectionStart!, el.selectionEnd!))
	).toBe(FILE);
	await shot(page, 'a2-file-actions-rename', browserName);
	// **Esc でやめると、開いた釦へ戻る。**
	await page.keyboard.press('Escape');
	await expect(actions.getByRole('button', { name: '名前を変える' })).toBeFocused();
	expect(await calledWith(page, 'remote_file_rename')).toHaveLength(0);

	// 権限を変える —— 今の権限が入り、欄に焦点が在る。
	await actions.getByRole('button', { name: '権限を変える' }).click();
	const mode = actions.getByRole('textbox');
	await expect(mode).toHaveValue('0644');
	await expect(mode).toBeFocused();
	await shot(page, 'a3-file-actions-chmod', browserName);
	await page.keyboard.press('Escape');
	await expect(actions.getByRole('button', { name: '権限を変える' })).toBeFocused();

	// 消す —— 場所の欄に別の場所を**打っただけ**（Enter は押さない）。宛先は動かない。
	await path.fill('/tmp/elsewhere');
	await actions.locator('button.danger').click();
	const ask = actions.locator('[role="alert"]');
	await expect(ask).toContainText(`/srv/app/${FILE}`);
	await expect(ask).not.toContainText('elsewhere');
	// **焦点は「やめる」側。**開いた勢いの Enter で消えない。
	expect(await focusedText(page)).toBe('やめる');
	await shot(page, 'a4-file-actions-delete-confirm', browserName);
	await page.keyboard.press('Enter');
	await expect(ask).toHaveCount(0);
	expect(await calledWith(page, 'remote_file_remove')).toHaveLength(0);

	// もう一度開いて、今度は消す。**一覧に出ている階層のものが、名指しの接続で消える。**
	await actions.locator('button.danger').click();
	await actions.getByRole('button', { name: /消す/ }).first().click();
	await expect
		.poll(async () => (await calledWith(page, 'remote_file_remove')).map((call) => call.args))
		.toEqual([{ connection: ON, path: `/srv/app/${FILE}` }]);
});

test('the confirmation opens on the safe answer, and stopping the AI stops every pane it holds', async ({
	page,
	browserName
}) => {
	// Arrange —— 同じ接続に、AI が握っている端末が 2 枚。
	await setup(page, {
		console_holder: { holder: 'ai', connection: ON },
		console_list: [
			{ id: 1, connection: ON, holder: 'ai' },
			{ id: 2, connection: ON, holder: 'ai' }
		]
	});
	const stop = page.locator('button.stop-ai');
	await expect(stop).toBeEnabled();

	// Act —— ［AI を止める］をキーボードで押すと、確かめの箱が出る。
	// （WebKit はマウスで押した釦に焦点を置かないので、焦点の戻り先はキーボードで測る）
	await stop.focus();
	await page.keyboard.press('Enter');
	const dialog = page.getByRole('dialog');
	await expect(dialog).toBeVisible();

	// Assert —— **焦点は［いいえ］側。**Enter を打っても、止めたことにならない。
	await expect(dialog.getByRole('button').first()).toBeFocused();
	await shot(page, 'b1-confirm-dialog-focus-on-safe-button', browserName);
	await page.keyboard.press('Enter');
	await expect(dialog).toBeHidden();
	expect(await calledWith(page, 'mcp_stop')).toHaveLength(0);
	// **閉じたら、開く前に居た釦へ焦点が戻る。**
	await expect(stop).toBeFocused();

	// 今度は「はい」。**AI が握っている面を、番号で全部止め、口も閉じる。**
	await stop.click();
	await dialog.getByRole('button').last().click();
	await expect
		.poll(async () => (await calledWith(page, 'console_stop_of')).map((call) => call.args))
		.toEqual([{ consoleId: 1 }, { consoleId: 2 }]);
	expect(await calledWith(page, 'mcp_stop')).toHaveLength(1);
	expect(await calledWith(page, 'standing_revoke_all')).toHaveLength(1);
	// 接続の名前で止める口は使わない（2 枚ある日に断られる）。
	expect(await calledWith(page, 'console_stop')).toHaveLength(0);
});

test('taking a pane back names that pane, even with two on the same connection', async ({
	page,
	browserName
}) => {
	// Arrange
	await setup(page, {
		console_holder: { holder: 'ai', connection: ON },
		console_list: [
			{ id: 1, connection: ON, holder: 'ai' },
			{ id: 2, connection: ON, holder: 'ai' }
		]
	});
	await page.locator('nav.tabs [data-agent-view="console"]').click();
	// 実行体からの知らせで、面が 2 枚並ぶ。
	await emitEvent(page, 'console://list', [
		{ id: 1, connection: ON, holder: 'ai' },
		{ id: 2, connection: ON, holder: 'ai' }
	]);
	const panes = page.locator('.console-panes section.pane');
	await expect(panes).toHaveCount(2);

	// Act —— AI が握っている 2 枚目に打とうとする。
	await panes.nth(1).locator('.screen').click();
	await page.keyboard.type('x');
	const take = panes.nth(1).getByRole('button', { name: '取り返す' });
	await expect(take).toBeVisible();
	await shot(page, 'c1-console-pane-take-back', browserName);
	await take.click();

	// Assert —— **面の番号で届く。**接続の名前では届けない（2 枚ある日に断られる）。
	await expect
		.poll(async () => (await calledWith(page, 'console_take_of')).map((call) => call.args))
		.toEqual([{ consoleId: 2 }]);
	expect(await calledWith(page, 'console_take')).toHaveLength(0);
	// 大きさも番号で伝える。
	const resized = await calledWith(page, 'console_resize');
	expect(resized).toHaveLength(0);
});
