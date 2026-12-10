/**
 * **端末の操作が断られたら、その理由は表示の言語で出る**（Issue #35）。
 *
 * 端末を開く・渡す・取り返す・止めるは `+page.svelte` に在り、描いて確かめるものがまだありません
 * （面そのものは `ConsolePane.svelte.test.ts` が描いて確かめています）。
 *
 * 実行体はこれらの口から符丁を返します。受ける側が `String(error)` のままだと、
 * 帯には `[object Object]` が出ます。**ここが見るのはソースの形だけ**です ——
 * 「符丁を返す口なのに、文字へ潰している」という 1 つの壊れ方を止めます。
 */
import { describe, expect, test } from 'vitest';

import rustSource from '../../src-tauri/src/session_cmd.rs?raw';
import page from '../routes/+page.svelte?raw';

/** 人の画面から呼ぶ、端末の口。 */
const CONSOLE_COMMANDS = [
	'console_open',
	'console_open_another',
	'console_give',
	'console_take',
	'console_take_of',
	'console_stop_of'
];

/** その口を呼んだあと、最初に来る `catch` の中身。 */
function catchAfter(source: string, command: string): string | null {
	const called = source.search(new RegExp(`invoke(?:<[^>]*>)?\\('${command}'`));
	if (called === -1) return null;
	const caught = source.indexOf('catch (error: unknown) {', called);
	if (caught === -1) return null;
	return source.slice(caught, source.indexOf('\n\t\t}', caught));
}

describe('端末の口が断られたとき', () => {
	test.each(CONSOLE_COMMANDS)('%s hands the failure to the shared helper', (command) => {
		const body = catchAfter(page, command);

		// **この検査自体が空振りしていないこと。**呼ぶ所が無くなったら、ここで気づく。
		expect(body, `${command} を呼ぶ所が見つからない`).not.toBeNull();
		expect(body).toContain('showFailure(error)');
		expect(body).not.toContain('String(error)');
	});

	test.each(CONSOLE_COMMANDS)('%s returns a code from the backend, not a sentence', (command) => {
		const at = rustSource.indexOf(`pub async fn ${command}(`);
		expect(at, `${command} が実行体に無い`).toBeGreaterThan(-1);

		const signature = rustSource.slice(at, rustSource.indexOf('{', at));
		expect(signature).toContain('ScreenFailure>');
	});

	test('the pane passes its failures on with the details', () => {
		// 面（`ConsolePane`）は、文と詳細の 2 つを渡してきます。**詳細を落とさない。**
		expect(page).toMatch(/onfailure=\{\(message, detail\) =>/);
	});

	test('stopping the AI does not print [object Object] for a refused console', () => {
		// ［AI を止める］は端末を番号で止めます。その口も符丁を返すので、同じ口で文にします。
		expect(page).toMatch(/stopAiNow\(invoke, consolesOpen, \(error\) =>/);
	});
});
