/**
 * **［AI を止める］は、途中で 1 つ失敗しても、口を閉じる所まで行く。**
 *
 * 以前は、端末を止める呼び出しが同じ `try` の先頭側に在り、そこで失敗すると
 * **許可を外す所にも、口（MCP）を閉じる所にも届きませんでした** ——
 * 「止めた」と押したのに、AI は次の呼びかけで戻って来られます。
 * しかも端末は接続の名前で止めていたので、同じ接続に 2 枚ある日は必ず失敗しました。
 */
import { describe, expect, test } from 'vitest';

import type { ConsolePane } from './console-panes';
import { stopAi } from './stop-ai';

type Call = { cmd: string; args?: Record<string, unknown> };

/**
 * 呼ばれた順を控える実行体の代わり。`failing` に入れた命令だけ失敗する。
 * `open` は、実行体が「いま開いている」と答える端末。
 */
function fakeEngine(
	failing: (call: Call) => boolean = () => false,
	open: readonly ConsolePane[] = PANES
) {
	const calls: Call[] = [];
	const invoke = (cmd: string, args?: Record<string, unknown>): Promise<unknown> => {
		const call = { cmd, args };
		calls.push(call);
		if (failing(call)) return Promise.reject(`${cmd} failed`);
		return Promise.resolve(cmd === 'console_list' ? open : undefined);
	};
	return { calls, invoke };
}

const PANES: readonly ConsolePane[] = [
	{ id: 1, connection: 'test-a', holder: 'ai' },
	{ id: 2, connection: 'test-a', holder: 'human' },
	{ id: 3, connection: 'test-a', holder: 'ai' },
	{ id: 4, connection: 'test-b', holder: 'ai' }
];

describe('AI を止める', () => {
	test('stops every console the AI holds, by number, and leaves the person’s alone', async () => {
		// Arrange
		const engine = fakeEngine();

		// Act
		const result = await stopAi(engine.invoke, PANES);

		// Assert
		const stopped = engine.calls
			.filter((call) => call.cmd === 'console_stop_of')
			.map((call) => call.args?.consoleId);
		expect(stopped).toEqual([1, 3, 4]);
		// **接続の名前で止める口は使わない**（2 枚ある日に断られる）。
		expect(engine.calls.some((call) => call.cmd === 'console_stop')).toBe(false);
		expect(result).toEqual({ mcpClosed: true, allowancesRevoked: true, failures: [] });
	});

	test('still closes the MCP door when stopping a console fails', async () => {
		const engine = fakeEngine((call) => call.cmd === 'console_stop_of');

		const result = await stopAi(engine.invoke, PANES);

		expect(engine.calls.map((call) => call.cmd)).toContain('mcp_stop');
		expect(engine.calls.map((call) => call.cmd)).toContain('standing_revoke_all');
		expect(result.mcpClosed).toBe(true);
		// **失敗は握り潰さない。**止まらなかった面の分だけ残る。
		expect(result.failures).toHaveLength(3);
	});

	test('closes the door before the consoles, which are the likeliest to fail', async () => {
		const engine = fakeEngine();

		await stopAi(engine.invoke, PANES);

		const order = engine.calls.map((call) => call.cmd);
		expect(order.indexOf('mcp_stop')).toBeLessThan(order.indexOf('console_stop_of'));
		// **止めたのに許可だけ残る、を作らない。**口を閉じる前に外す。
		expect(order.indexOf('standing_revoke_all')).toBeLessThan(order.indexOf('mcp_stop'));
		// **出力を端末より先に止める。**端末を先に閉じると、残りが流れ続ける。
		expect(order.indexOf('stop_stream')).toBeLessThan(order.indexOf('console_stop_of'));
		expect(order.indexOf('stop_stream')).toBeLessThan(order.indexOf('mcp_stop'));
	});

	test('still closes the door when stopping the output or revoking fails', async () => {
		const engine = fakeEngine(
			(call) => call.cmd === 'stop_stream' || call.cmd === 'standing_revoke_all'
		);

		const result = await stopAi(engine.invoke, PANES);

		expect(result.mcpClosed).toBe(true);
		expect(result.allowancesRevoked).toBe(false);
		expect(result.failures).toHaveLength(2);
		expect(engine.calls.filter((call) => call.cmd === 'console_stop_of')).toHaveLength(3);
	});

	test('a console that fails to stop does not keep the next one running', async () => {
		const engine = fakeEngine((call) => call.cmd === 'console_stop_of' && call.args?.consoleId === 1);

		const result = await stopAi(engine.invoke, PANES);

		const stopped = engine.calls
			.filter((call) => call.cmd === 'console_stop_of')
			.map((call) => call.args?.consoleId);
		expect(stopped).toEqual([1, 3, 4]);
		expect(result.failures).toEqual(['console_stop_of failed']);
	});

	test('says the door is still open when closing it failed, and goes on', async () => {
		const engine = fakeEngine((call) => call.cmd === 'mcp_stop');

		const result = await stopAi(engine.invoke, PANES);

		expect(result.mcpClosed).toBe(false);
		expect(result.allowancesRevoked).toBe(true);
		expect(result.failures).toEqual(['mcp_stop failed']);
		expect(engine.calls.filter((call) => call.cmd === 'console_stop_of')).toHaveLength(3);
	});

	test('asks the engine which consoles are open, rather than trusting what the screen remembers', async () => {
		// **画面の一覧は、知らせを取りこぼすと空のまま。**空を信じると、1 枚も止めない。
		const engine = fakeEngine();

		await stopAi(engine.invoke, []);

		const stopped = engine.calls
			.filter((call) => call.cmd === 'console_stop_of')
			.map((call) => call.args?.consoleId);
		expect(stopped).toEqual([1, 3, 4]);
	});

	test('falls back to what the screen remembers when the engine cannot say', async () => {
		const engine = fakeEngine((call) => call.cmd === 'console_list');

		const result = await stopAi(engine.invoke, [{ id: 9, connection: 'test-a', holder: 'ai' }]);

		const stopped = engine.calls
			.filter((call) => call.cmd === 'console_stop_of')
			.map((call) => call.args?.consoleId);
		expect(stopped).toEqual([9]);
		// **聞けなかったことも、握り潰さない。**
		expect(result.failures).toEqual(['console_list failed']);
	});
});

describe('止められなかった理由の書き方', () => {
	test('lets the screen put a structured refusal into words', async () => {
		// 端末を止める口は、文ではなく符丁を返します（Issue #35）。
		// **そのまま文字にすると `[object Object]` になる**ので、文にする口を渡せます。
		const refusal = { code: 'consoleNotOpen' };
		const invoke = (cmd: string): Promise<unknown> =>
			cmd === 'console_stop_of'
				? Promise.reject(refusal)
				: Promise.resolve(cmd === 'console_list' ? PANES.slice(0, 1) : undefined);

		const result = await stopAi(invoke, PANES, (error) =>
			error === refusal ? 'No console is open.' : 'unexpected'
		);

		expect(result.failures).toEqual(['No console is open.']);
	});
});
