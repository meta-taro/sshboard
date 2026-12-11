/**
 * **人の画面が呼ぶ口は、断った理由を符丁で返し、画面はそれを文にしてから出す**（Issue #38）。
 *
 * ファイルと端末の口は先に直してあります（`console-failure-wiring.test.ts`）。
 * ここは残り —— 接続の管理・提案・点検・出先の許可・期限付きの許可・書き出しと取り込み。
 *
 * 実行体が符丁（オブジェクト）を返すのに、受ける側が `String(error)` のままだと、
 * 帯には `[object Object]` が出ます。**ここが見るのはソースの形だけ**です。
 * 文そのものは `screen-failure.test.ts` が、描いた結果は各部品の試験が見ています。
 */
import { describe, expect, test } from 'vitest';

import bundleCmd from '../../src-tauri/src/bundle_cmd.rs?raw';
import checkCmd from '../../src-tauri/src/check_cmd.rs?raw';
import commands from '../../src-tauri/src/commands.rs?raw';
import connectionsCmd from '../../src-tauri/src/connections_cmd.rs?raw';
import grantCmd from '../../src-tauri/src/console_grant_cmd.rs?raw';
import journalCmd from '../../src-tauri/src/journal_cmd.rs?raw';
import remoteCmd from '../../src-tauri/src/remote_cmd.rs?raw';
import sessionCmd from '../../src-tauri/src/session_cmd.rs?raw';
import page from '../routes/+page.svelte?raw';

import aboutDialog from './components/AboutDialog.svelte?raw';
import journalDialog from './components/BandJournalDialog.svelte?raw';
import bundleDialog from './components/BundleDialog.svelte?raw';
import connectPanel from './components/ConnectPanel.svelte?raw';
import connectionManager from './components/ConnectionManager.svelte?raw';

/** 人の画面が呼ぶ口と、それが在るソース。**断ることがあるものだけ**を並べます。 */
const COMMANDS: ReadonlyArray<readonly [string, string]> = [
	['connections_list', connectionsCmd],
	['connection_save', connectionsCmd],
	['connection_move', connectionsCmd],
	['connection_delete', connectionsCmd],
	['connection_password_save', connectionsCmd],
	['connection_passphrase_save', connectionsCmd],
	['connection_has_password', connectionsCmd],
	['connection_has_passphrase', connectionsCmd],
	['ssh_config_candidates', connectionsCmd],
	['bundle_export', bundleCmd],
	['bundle_import', bundleCmd],
	['checks_overview', checkCmd],
	['check_run', checkCmd],
	['check_proposal_save', checkCmd],
	['remote_begin', remoteCmd],
	['remote_confirm', remoteCmd],
	['remote_remove', remoteCmd],
	['console_grant', grantCmd],
	['operation_register', sessionCmd],
	['operation_answer', sessionCmd],
	['operation_answer_standing', sessionCmd],
	['console_answer', sessionCmd],
	['host_key_trust', sessionCmd],
	['host_key_refuse', sessionCmd],
	['attention_set', sessionCmd],
	['band_ack', commands],
	['band_export', commands],
	['mcp_stop', commands],
	['journal_days', journalCmd],
	['journal_read', journalCmd]
];

/** その口の、名前から本体の `{` まで。 */
function signatureOf(source: string, command: string): string | null {
	const at = source.search(new RegExp(`pub (?:async )?fn ${command}\\(`));
	if (at === -1) return null;
	return source.slice(at, source.indexOf(' {\n', at));
}

describe('実行体の口', () => {
	test.each(COMMANDS)('%s returns a code, not a sentence', (command, source) => {
		const signature = signatureOf(source, command);

		// **この検査自体が空振りしていないこと。**口の名前が変わったら、ここで気づく。
		expect(signature, `${command} が実行体に無い`).not.toBeNull();
		expect(signature).toContain('ScreenFailure>');
		expect(signature).not.toContain(', String>');
	});

	test('a failed connect carries the code next to the sentence', () => {
		// 繋ぐ口は、問い（ホスト鍵・パスフレーズ）と分けるために別の形で返します。
		const other = sessionCmd.slice(sessionCmd.indexOf('pub enum ConnectFailure'));

		expect(other.slice(0, other.indexOf('\n}'))).toMatch(/failure: (Box<)?ScreenFailure/);
	});

	test('no command a person calls builds a Japanese sentence for the screen', () => {
		// 文字列で断る口が残っていないこと（`Result<…, String>` で、中で `Err(` か `map_err` を書くもの）。
		const leftovers: string[] = [];
		for (const [name, source] of [
			['bundle_cmd', bundleCmd],
			['check_cmd', checkCmd],
			['connections_cmd', connectionsCmd],
			['console_grant_cmd', grantCmd],
			['journal_cmd', journalCmd],
			['remote_cmd', remoteCmd]
		] as const) {
			// 保管庫の橋（`SecretVault`）は別の crate の決まりで文字列を返します。画面へは出ません。
			const commandsOnly = source.replace(/impl SecretVault for OsVault \{[\s\S]*?\n\}/, '');
			if (/map_err\(\|error\| error\.to_string\(\)\)/.test(commandsOnly)) leftovers.push(name);
			if (/Err\(format!\(/.test(commandsOnly)) leftovers.push(name);
		}
		expect(leftovers).toEqual([]);
	});
});

describe('画面の受け方', () => {
	const SCREENS: ReadonlyArray<readonly [string, string]> = [
		['+page.svelte', page],
		['ConnectionManager.svelte', connectionManager],
		['ConnectPanel.svelte', connectPanel],
		['BundleDialog.svelte', bundleDialog],
		['BandJournalDialog.svelte', journalDialog],
		['AboutDialog.svelte', aboutDialog]
	];

	test.each(SCREENS)('%s never squashes a failure into a string', (_name, source) => {
		// コメントの中の説明は数えません（なぜそう書かないかの説明に、この字が出てきます）。
		const code = source
			.split('\n')
			.filter((line) => !/^\s*(\/\/|\*|\/\*|<!--)/.test(line))
			.join('\n');

		expect(code).not.toContain('String(error)');
	});

	test.each(SCREENS)('%s turns failures into sentences through the shared helper', (_name, source) => {
		expect(source).toContain('shownFailure');
	});

	test('the page hands every refused call to the helper that keeps the details', () => {
		for (const command of [
			'operation_register',
			'operation_answer',
			'operation_answer_standing',
			'checks_overview',
			'check_run',
			'check_proposal_save',
			'console_grant',
			'console_answer',
			'attention_set',
			'band_export'
		]) {
			const called = page.search(new RegExp(`invoke(?:<[^>]*>)?\\(\\s*'${command}'`));
			expect(called, `${command} を呼ぶ所が見つからない`).toBeGreaterThan(-1);

			const caught = page.indexOf('catch (error: unknown) {', called);
			const body = page.slice(caught, page.indexOf('\n\t\t}', caught));
			expect(body, command).toContain('showFailure(error)');
		}
	});

	test('the away-approval window gets a sentence and its details, not a raw error', () => {
		for (const command of ['remote_begin', 'remote_confirm', 'remote_remove']) {
			const called = page.indexOf(`'${command}'`);
			const caught = page.indexOf('catch (error: unknown) {', called);
			const body = page.slice(caught, page.indexOf('\n\t\t}', caught));

			expect(body, command).toContain('remoteFailure = describeFailure(error)');
		}
	});
});
