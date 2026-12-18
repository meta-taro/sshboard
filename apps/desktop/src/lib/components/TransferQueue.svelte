<script lang="ts">
	/**
	 * **転送の列の面。**人が画面から上げる・落とすものが、ここに並びます。
	 *
	 * 列そのものは実行体が持ち、接続ごとに 1 件ずつ動かします。ここは届いた知らせを描き、
	 * 取り消しと片付けを頼むだけです。**開き直しても、いまの列を取り寄せて続きから描きます**
	 * （ほかの面を見ているあいだも、転送は止まりません）。
	 *
	 * - 状態は**文字で**出します（色だけに頼らない）
	 * - 止まった行（失敗・取り消し）に大きさを出しません —— 並んでいたら、動いたと読まれます
	 * - 何も並んでいないときは、場所を取りません
	 *
	 * AI の転送はここに並びません（下の「転送」の列に、誰が動かしたかと一緒に残ります）。
	 */
	import { invoke } from '@tauri-apps/api/core';
	import { listen } from '@tauri-apps/api/event';
	import { onMount } from 'svelte';

	import { i18n } from '$lib/i18n/i18n.svelte';
	import type { MessageKey } from '$lib/i18n/messages';
	import { shownFailure, type ShownFailure } from '$lib/screen-failure';
	import { humanSize } from '$lib/session.svelte';
	import {
		asQueueItems,
		fraction,
		isFinished,
		isQueueItem,
		merge,
		QUEUE_EVENT,
		tally,
		type QueueItem
	} from '$lib/transfer-queue';

	import FailureNote from './FailureNote.svelte';
	import Icon from './Icon.svelte';

	interface Props {
		/** 1 件が終わった（済んだ・失敗した・取り消した）とき。2 つ目は、そのときの列。 */
		onsettled?: (item: QueueItem, all: readonly QueueItem[]) => void;
	}

	let { onsettled }: Props = $props();

	let items = $state<QueueItem[]>([]);
	/** 取り消しを頼んで、止まったという知らせを待っている行。 */
	let cancelling = $state<number[]>([]);
	/** 取り消し・片付けを頼めなかった理由。 */
	let failure = $state<ShownFailure | null>(null);

	const counts = $derived(tally(items));

	function take(payload: unknown) {
		if (!isQueueItem(payload)) return;
		const before = items.find((held) => held.id === payload.id);
		items = merge(items, payload);
		if (!isFinished(payload.state)) return;
		cancelling = cancelling.filter((id) => id !== payload.id);
		// **終わったことを伝えるのは 1 回だけ**（同じ知らせが重ねて届くことがある）。
		if (before && isFinished(before.state)) return;
		onsettled?.(payload, items);
	}

	function fail(error: unknown) {
		failure = shownFailure(error, (key, vars) => i18n.t(key, vars));
	}

	async function cancel(item: QueueItem) {
		failure = null;
		cancelling = [...cancelling, item.id];
		try {
			await invoke('transfer_cancel', { id: item.id });
		} catch (error: unknown) {
			cancelling = cancelling.filter((id) => id !== item.id);
			fail(error);
		}
	}

	async function cancelAll() {
		failure = null;
		try {
			await invoke('transfer_cancel_all');
		} catch (error: unknown) {
			fail(error);
		}
	}

	async function clearFinished() {
		failure = null;
		try {
			items = asQueueItems(await invoke('transfer_clear_finished'));
		} catch (error: unknown) {
			fail(error);
		}
	}

	/** その行の状態の文。取り消しを頼んだ行は、止まるまで「取り消しています」。 */
	function stateKey(item: QueueItem): MessageKey {
		if (item.state === 'running' && cancelling.includes(item.id)) return 'queue.state.cancelling';
		return `queue.state.${item.state}`;
	}

	/** 大きさの欄。**止まった行には出しません。** */
	function amount(item: QueueItem): string {
		if (item.state === 'failed' || item.state === 'cancelled') return '';
		if (item.state === 'done') return humanSize(item.done);
		if (item.state === 'waiting') return item.total === null ? '' : humanSize(item.total);
		if (item.total === null) return humanSize(item.done);
		return i18n.t('queue.progress', { done: humanSize(item.done), total: humanSize(item.total) });
	}

	function percent(item: QueueItem): number | null {
		const share = fraction(item);
		return share === null ? null : Math.round(share * 100);
	}

	onMount(() => {
		let stop: (() => void) | undefined;
		let gone = false;
		void (async () => {
			try {
				// **先に購読してから、いまの列を取り寄せる。**逆だと、あいだの知らせを落とします。
				const unlisten = await listen<unknown>(QUEUE_EVENT, (event) => take(event.payload));
				if (gone) {
					unlisten();
					return;
				}
				stop = unlisten;
				const listed = asQueueItems(await invoke('transfer_queue_list'));
				// 取り寄せているあいだに届いた知らせのほうが新しい。**古いほうで上書きしない。**
				items = items.reduce(merge, listed);
			} catch (error: unknown) {
				fail(error);
			}
		})();
		return () => {
			gone = true;
			stop?.();
		};
	});
</script>

{#if items.length > 0 || failure}
	<section class="queue" aria-label={i18n.t('queue.label')}>
		<div class="head">
			<span class="label">{i18n.t('queue.label')}</span>
			{#if counts.active > 0}
				<span class="note">{i18n.t('queue.left', { count: counts.active })}</span>
			{/if}
			<span class="tools">
				{#if counts.active > 0}
					<button type="button" onclick={cancelAll}>{i18n.t('queue.cancelAll')}</button>
				{/if}
				{#if counts.finished > 0}
					<button type="button" onclick={clearFinished}>{i18n.t('queue.clear')}</button>
				{/if}
			</span>
		</div>

		{#if failure}
			<FailureNote {failure} />
		{/if}

		<ol>
			{#each items as item (item.id)}
				{@const share = percent(item)}
				{@const size = amount(item)}
				<li data-state={item.state}>
					<div class="line">
						<!-- 向き。**↑ が上げる、↓ が落とす。**読み上げには文字で渡します。 -->
						<span class="dir" role="img" aria-label={i18n.t(`transfer.${item.direction}`)}>
							<Icon name={item.direction === 'up' ? 'arrow-up' : 'arrow-down'} size={11} />
						</span>
						<span class="what" data-secret>{item.name}</span>
						{#if size}<span class="size">{size}</span>{/if}
						<span class="state">{i18n.t(stateKey(item))}</span>
						{#if !isFinished(item.state)}
							<button
								type="button"
								onclick={() => cancel(item)}
								disabled={cancelling.includes(item.id)}
								aria-label={i18n.t('queue.cancel.one', { name: item.name })}
							>
								{i18n.t('queue.cancel')}
							</button>
						{/if}
					</div>
					{#if item.state === 'running'}
						<!-- 全体が分からないあいだは、割合を名乗りません（読み上げは「進行中」とだけ言う）。 -->
						<div
							class="bar"
							class:unknown={share === null}
							role="progressbar"
							aria-label={item.name}
							aria-valuemin={share === null ? undefined : 0}
							aria-valuemax={share === null ? undefined : 100}
							aria-valuenow={share ?? undefined}
						>
							<div class="fill" style:transform={`scaleX(${(share ?? 100) / 100})`}></div>
						</div>
					{/if}
					{#if item.state === 'failed' && item.failure}
						<FailureNote failure={shownFailure(item.failure, (key, vars) => i18n.t(key, vars))} />
					{/if}
				</li>
			{/each}
		</ol>
	</section>
{/if}

<style>
	/* 色は tokens.css の変数だけ。形は下の「転送」の列（TransferList）に合わせています。 */
	.queue {
		display: flex;
		flex-direction: column;
		gap: 0.3rem;
		flex: 0 0 auto;
		min-height: 0;
		min-width: 0;
		background: var(--surface);
		border-radius: 12px;
		padding: 10px 14px;
		box-shadow: var(--lift-core);
	}

	.head {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.2rem 0.5rem;
		min-width: 0;
	}

	.label {
		font-size: var(--text-sm);
		font-weight: 700;
		color: var(--fg);
		flex: none;
	}

	.note {
		font-size: var(--text-sm);
		color: var(--fg-dim);
		min-width: 0;
	}

	.tools {
		display: flex;
		flex-wrap: wrap;
		gap: 0.3rem;
		margin-left: auto;
	}

	ol {
		margin: 0;
		padding: 0;
		list-style: none;
		overflow-y: auto;
		/* **面を押し広げない。**多いときは、この中でスクロールします。 */
		max-height: 7.5rem;
		min-height: 0;
	}

	li {
		padding: 0.16rem 0.2rem;
		font-size: var(--text-sm);
		border-bottom: 1px solid var(--hairline);
		min-width: 0;
	}

	/* **止まった行は赤。**押し流されると「動いた」と読まれます（文字でも言っています）。 */
	li[data-state='failed'] {
		background: var(--danger-soft);
	}

	.line {
		display: flex;
		/* 狭いときは折り返す。**はみ出させて切るより、縦に伸びるほうがまし。** */
		flex-wrap: wrap;
		align-items: center;
		gap: 0.1rem 0.45rem;
		min-width: 0;
	}

	.dir {
		display: inline-flex;
		flex: none;
		color: var(--fg-dim);
	}

	.what {
		flex: 1 1 8rem;
		min-width: 0;
		font-family: var(--font-mono);
		overflow-wrap: anywhere;
	}

	.size {
		flex: none;
		font-family: var(--font-mono);
		font-size: var(--text-xs);
		color: var(--fg-dim);
		font-variant-numeric: tabular-nums;
	}

	.state {
		flex: none;
		font-size: var(--text-xs);
		font-weight: 600;
		color: var(--fg-muted);
	}

	li[data-state='running'] .state {
		color: var(--human);
	}

	li[data-state='failed'] .state {
		color: var(--danger);
	}

	.bar {
		height: 3px;
		margin-top: 0.2rem;
		border-radius: var(--r-pill);
		background: var(--hairline-strong);
		overflow: hidden;
	}

	/* 人の転送なので、人の色。**幅ではなく `transform` を動かします**（DESIGN.md）。 */
	.fill {
		height: 100%;
		background: var(--human);
		transform-origin: left center;
		transition: transform 220ms var(--ease);
	}

	.bar.unknown .fill {
		opacity: 0.35;
	}

	@media (prefers-reduced-motion: reduce) {
		.fill {
			transition: none;
		}
	}

	button {
		display: inline-flex;
		align-items: center;
		font: inherit;
		font-size: var(--text-xs);
		padding: 0 10px;
		/* **押せる大きさは 24px から**（WCAG 2.2）。 */
		min-height: 24px;
		border-radius: var(--r-pill);
		border: 0;
		background: var(--shell-bg);
		color: var(--fg-muted);
		box-shadow: inset 0 0 0 1px var(--hairline-strong);
		cursor: pointer;
		flex: none;
		white-space: nowrap;
		transition: background var(--fast) var(--ease); /* 動きを減らす設定で 0 になる */
	}

	button:hover:not(:disabled) {
		background: var(--surface-2);
	}

	button:disabled {
		opacity: 0.45;
		cursor: default;
	}
</style>
