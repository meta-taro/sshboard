<!--
	**断られた理由を出す赤い帯**（Issue #35）。

	短い文は表示の言語で出し、実行体やサーバーが言った元の文は「詳細」に畳みます。
	元の文は日本語のことがあり、AI に向けた書き方も混ざるので、文の中へは入れません。
	畳んであるだけで、**何も捨てていません**（報告のときに開いて写せます）。
-->
<script lang="ts">
	import { i18n } from '$lib/i18n/i18n.svelte';
	import type { ShownFailure } from '$lib/screen-failure';

	interface Props {
		failure: ShownFailure;
		/** 画面の上の帯として出すか（余白が広い）。既定は面の中の 1 行。 */
		wide?: boolean;
	}

	let { failure, wide = false }: Props = $props();
</script>

<div class="failure" class:wide role="alert">
	<span class="sentence">{failure.text}</span>
	{#if failure.detail}
		<details>
			<summary>{i18n.t('fail.details')}</summary>
			<p class="raw">{failure.detail}</p>
		</details>
	{/if}
</div>

<style>
	.failure {
		margin: 0;
		font-size: var(--text-sm);
		padding: 0.3rem 0.5rem;
		border-radius: var(--r-core);
		color: var(--danger);
		background: var(--danger-soft);
	}

	.failure.wide {
		padding: 0.55rem 0.8rem;
		border-radius: var(--r-control);
		font-size: var(--text-control);
	}

	details {
		margin-top: 0.25rem;
	}

	summary {
		cursor: pointer;
		width: fit-content;
		font-size: var(--text-sm);
	}

	.raw {
		margin: 0.25rem 0 0;
		font-size: var(--text-sm);
		/* 元の文はパスや長い 1 行を含む。**はみ出させず、折り返して全部見せる。** */
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		user-select: text;
	}
</style>
