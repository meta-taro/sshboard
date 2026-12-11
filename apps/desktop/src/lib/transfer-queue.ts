/**
 * **人の画面の転送の列**（画面の側の形と規則）。
 *
 * 列そのものは実行体が持ちます（`transfer_queue.rs`）。画面は 1 件ずつ届く知らせを
 * 受けて、同じ並びを描くだけです。**ここは描く前の計算だけ**で、Tauri も部品も要りません。
 */
import type { ScreenFailure } from '$lib/screen-failure';

/** 列の 1 件が変わったことの知らせ（並んだ・動き出した・進んだ・終わった）。 */
export const QUEUE_EVENT = 'transfer-queue://item';

export type QueueState = 'waiting' | 'running' | 'done' | 'failed' | 'cancelled';

/** 画面へ届く 1 件。Rust 側の `ItemView` と対。 */
export interface QueueItem {
	readonly id: number;
	/** 接続の識別子。 */
	readonly connection: string;
	readonly direction: 'up' | 'down';
	readonly name: string;
	/** サーバー側のフォルダ。 */
	readonly remoteDir: string;
	readonly state: QueueState;
	/** 済んだバイト数。 */
	readonly done: number;
	/** 全体の大きさ。**分からないあいだは `null`。** */
	readonly total: number | null;
	/** 失敗した理由（符丁）。文にするのは `screen-failure.ts`。 */
	readonly failure: ScreenFailure | null;
}

/** 状態の進み方。**大きいほうへしか進みません。** */
const ORDER: Record<QueueState, number> = {
	waiting: 0,
	running: 1,
	done: 2,
	failed: 2,
	cancelled: 2
};

export function isFinished(state: QueueState): boolean {
	return ORDER[state] === 2;
}

/** 実行体から届いたものが、列の 1 件の形をしているか。 */
export function isQueueItem(value: unknown): value is QueueItem {
	if (typeof value !== 'object' || value === null) return false;
	const item = value as Record<string, unknown>;
	return (
		typeof item.id === 'number' &&
		typeof item.connection === 'string' &&
		(item.direction === 'up' || item.direction === 'down') &&
		typeof item.name === 'string' &&
		typeof item.remoteDir === 'string' &&
		typeof item.state === 'string' &&
		item.state in ORDER &&
		typeof item.done === 'number' &&
		(item.total === null || typeof item.total === 'number')
	);
}

/** 使える行だけを残す。**一覧でないものが来ても、空の列として描きます。** */
export function asQueueItems(value: unknown): QueueItem[] {
	return Array.isArray(value) ? value.filter(isQueueItem) : [];
}

/** 届いた 1 件が、いま持っている 1 件より古いか。 */
function isStale(held: QueueItem, incoming: QueueItem): boolean {
	if (ORDER[incoming.state] !== ORDER[held.state]) return ORDER[incoming.state] < ORDER[held.state];
	return incoming.done < held.done;
}

/**
 * 知らせを列へ入れる（**渡された列は変えません**）。
 *
 * 同じ番号の行が在れば、その場で置き換えます。**前の状態へは戻しません** ——
 * 知らせは順番が前後することがあるためです。
 */
export function merge(items: readonly QueueItem[], incoming: QueueItem): QueueItem[] {
	if (!items.some((held) => held.id === incoming.id)) return [...items, incoming];
	return items.map((held) =>
		held.id === incoming.id && !isStale(held, incoming) ? incoming : held
	);
}

/** 進み具合（0〜1）。**全体が分からないあいだは `null`。** */
export function fraction(item: QueueItem): number | null {
	if (item.state === 'done') return 1;
	if (item.total === null) return null;
	if (item.total === 0) return 0;
	return Math.min(1, item.done / item.total);
}

/** まだ終わっていない件数と、終わった件数。 */
export function tally(items: readonly QueueItem[]): { active: number; finished: number } {
	const finished = items.filter((item) => isFinished(item.state)).length;
	return { active: items.length - finished, finished };
}

/**
 * その 1 件が、同じ接続の同じ場所へ同じ向きで動かす分の**最後か**。
 *
 * 一覧の読み直しを、1 件ごとではなく、まとまりの終わりに 1 回だけにするためです。
 */
export function isLastOfBatch(item: QueueItem, items: readonly QueueItem[]): boolean {
	return !items.some(
		(other) =>
			other.id !== item.id &&
			other.connection === item.connection &&
			other.direction === item.direction &&
			other.remoteDir === item.remoteDir &&
			!isFinished(other.state)
	);
}
