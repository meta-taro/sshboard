<script lang="ts">
	/**
	 * **この問いが何分待っているか**（2026-12-07・別の席からの報告）。
	 *
	 * 人がホスト鍵の確認に約 30 分気づかず、時間で課金される機械の分を捨てました。
	 * 出ているだけの問いは、どれだけ待たせているかが読めません。
	 * 数え始めは、この部品が画面に出たとき（＝問いが画面に届いたとき）です。
	 * 最初の 1 分は何も出しません（出たばかりの問いを急かさない）。
	 */
	import { onDestroy } from 'svelte';

	import { i18n } from '$lib/i18n/i18n.svelte';

	/** 数え直す間隔。分の表示なので、これで足ります。 */
	const TICK_MS = 15_000;

	const since = Date.now();
	let minutes = $state(0);
	const timer = setInterval(() => {
		minutes = Math.floor((Date.now() - since) / 60_000);
	}, TICK_MS);
	onDestroy(() => clearInterval(timer));
</script>

{#if minutes >= 1}
	<p class="waiting" role="status">{i18n.t('waiting.minutes', { count: minutes })}</p>
{/if}

<style>
	.waiting {
		margin: 0.4rem 0 0;
		font-size: var(--text-sm);
		font-weight: 600;
		color: var(--warning);
	}
</style>
