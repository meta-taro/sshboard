/**
 * **［AI を止める］の手順。**
 *
 * 止めるものは 4 つ —— 口（MCP）・「外すまで許可」・流れている出力・AI が握っている端末。
 *
 * **1 つの失敗で、残りを止め損ねない。**それぞれ別々に試し、失敗は集めて返します。
 * 以前は 1 本の `try` に並べてあり、端末を止める所で失敗すると口が開いたままでした
 * （「止めた」と言って止まっていないのが、いちばん悪い形）。
 *
 * **端末より先に口を閉じます。**端末を止める所がいちばん失敗しやすく
 * （握りが動いた・シェルが先に終わった）、そこで何が起きても口は閉じ終わっています。
 *
 * 画面（`+page.svelte`）から切り出したのは、**画面を描かずに順番と失敗の扱いを確かめる**ため。
 */
import type { ConsolePane } from './console-panes';

/** 実行体を呼ぶ口（Tauri の `invoke` と同じ形）。 */
export type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

export interface StopAiResult {
	/** 口（MCP）を閉じられたか。**偽なら、AI はまだ繋げる。** */
	readonly mcpClosed: boolean;
	/** 「外すまで許可」と端末の期限付きの許可を外せたか。 */
	readonly allowancesRevoked: boolean;
	/** 失敗したものの理由。**空なら全部止まった。** */
	readonly failures: readonly string[];
}

/**
 * - `known` … 画面が覚えている端末の一覧。**実行体に聞けなかったときの控え**です。
 *   画面の一覧は知らせ（`console://list`）で埋まるので、取りこぼしていると空のことがあります。
 * - `describe` … 失敗を文にする口。端末を止める口は文ではなく符丁を返すので、
 *   画面は表示の言語の文にする口を渡します（渡さなければ、そのまま文字にします）。
 */
export async function stopAi(
	invoke: Invoke,
	known: readonly ConsolePane[],
	describe: (error: unknown) => string = String
): Promise<StopAiResult> {
	const failures: string[] = [];
	/** 1 つ試す。**失敗しても投げず、理由を控えて先へ進む。** */
	const attempt = async (cmd: string, args?: Record<string, unknown>): Promise<boolean> => {
		try {
			await invoke(cmd, args);
			return true;
		} catch (error: unknown) {
			failures.push(describe(error));
			return false;
		}
	};

	// **出力を先に止める。**端末を先に閉じると、残りが流れ続けます。
	await attempt('stop_stream');
	// **「外すまで許可」を、口を閉じる前に外す。**止めたのに許可だけ残る、を作らない。
	const allowancesRevoked = await attempt('standing_revoke_all');
	// **口を閉じる。**ここまでのどれが失敗していても、必ずここへ来ます。
	const mcpClosed = await attempt('mcp_stop');
	// **端末は番号で、1 枚ずつ。**接続の名前で止めると、同じ接続に 2 枚ある日に断られます。
	// 口を閉じたあとに置くので、ここで失敗しても AI は戻って来られません。
	//
	// **どれが開いているかは、実行体に聞き直す。**画面の一覧が古いと、止め残します。
	let panes = known;
	try {
		panes = (await invoke('console_list')) as readonly ConsolePane[];
	} catch (error: unknown) {
		failures.push(describe(error));
	}
	for (const pane of panes.filter((open) => open.holder === 'ai')) {
		await attempt('console_stop_of', { consoleId: pane.id });
	}
	return { mcpClosed, allowancesRevoked, failures };
}
