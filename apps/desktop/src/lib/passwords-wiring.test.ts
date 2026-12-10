/**
 * **パスワードの面は、人だけのもの。その線が繋がっていること。**
 *
 * どれも、外れても型検査と部品の試験は通ります（画面を見るか、AI に撮らせるまで分からない）——
 *
 * - AI に見せる画面の名前（`VIEWS`）に入れない。入れると `show_view` で開けてしまう
 * - タブにエージェント専用カーソルの印（`data-agent-view`）を付けない
 * - 面を出す**前に**実行体へ伝える（伝わっているあいだ、撮影は面ごと伏せられる）
 * - 面を離れたら戻す。戻さないと、ほかの面まで伏せたまま撮られ続ける
 * - ［画面を伏せる］で、パスワード管理も閉じる
 */
import { describe, expect, test } from 'vitest';

import captureSource from '../../src-tauri/src/capture.rs?raw';
import source from '../routes/+page.svelte?raw';
import { VIEWS } from './view-request';

/** タブの並びの中の、パスワードの釦。 */
function passwordsTab(): string {
	const at = source.indexOf("class:active={view === 'passwords'}");
	expect(at, 'パスワードのタブが無い').toBeGreaterThan(-1);
	return source.slice(source.lastIndexOf('<button', at), source.indexOf('</button>', at));
}

describe('AI から開けない', () => {
	test('is not one of the views the AI can ask for', () => {
		expect(VIEWS as readonly string[]).not.toContain('passwords');
	});

	test('carries no mark the agent cursor could press', () => {
		expect(passwordsTab()).not.toContain('data-agent-view');
	});

	test('has no MCP tool that speaks of the vault', () => {
		// AI 向けの道具の部品を全部読む。**1 件も読めていなければ、見張れていない。**
		const sources = import.meta.glob('../../../../crates/sshboard-mcp/src/*.rs', {
			query: '?raw',
			import: 'default',
			eager: true
		}) as Record<string, string>;
		const files = Object.entries(sources);

		expect(files.length, 'MCP の部品を読めていない').toBeGreaterThan(5);
		const speaking = files.filter(([, text]) => /vault/i.test(text)).map(([name]) => name);
		expect(speaking).toEqual([]);
	});
});

describe('撮影に写さない', () => {
	test('tells the app before the screen is drawn, and only then shows it', () => {
		const show = source.slice(source.indexOf('async function showPasswords()'));
		const told = show.indexOf("await invoke('vault_screen', { shown: true })");
		const drawn = show.indexOf("humanShows('passwords')");

		expect(told, '実行体へ伝えていない').toBeGreaterThan(-1);
		expect(drawn, '面を出していない').toBeGreaterThan(told);
		expect(passwordsTab()).toContain('showPasswords()');
	});

	test('tells the app again when the person, or the AI, leaves the screen', () => {
		expect(source).toContain("invoke('vault_screen', { shown: false })");
	});

	test('the capture covers the screen even when asked not to', () => {
		const covered = captureSource.indexOf('crate::vault_cmd::covers(redact)');
		const told = captureSource.indexOf('self.tell_screen(true)', covered);
		const drawn = captureSource.indexOf('self.photograph_page(', covered);

		expect(covered, '撮影の口が、パスワードの面を見ていない').toBeGreaterThan(-1);
		expect(told, '伏せろと言っていない').toBeGreaterThan(covered);
		expect(drawn, '伏せる前に撮っている').toBeGreaterThan(told);
	});
});

describe('画面を伏せると閉じる', () => {
	test('locks the vault when the person hides the screen', () => {
		const toggle = source.slice(
			source.indexOf('function toggleMask()'),
			source.indexOf('async function showPasswords()')
		);

		expect(toggle).toContain('if (!redaction.on)');
		expect(toggle).toContain('vaultLock.now()');
	});
});
