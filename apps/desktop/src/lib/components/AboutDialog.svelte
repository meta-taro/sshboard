<script lang="ts">
	import { keepFocusInside } from '$lib/dialog-focus';
	/**
	 * 「sshboard について」。
	 *
	 * **版を確かめる場所は、ここです。**
	 *
	 * 自前タイトルバー（D17）にした結果、Windows では OS のメニューごと消え、
	 * **版を確かめる場所がどこにも無くなっていました**（実機で指摘）。
	 * 「表示」や「診断」へ散らしたのは誤りで、
	 * **普通に探す場所は「〜について」／ヘルプ**です。
	 *
	 * dbboard も同じ形（タイトルバーの `?` → ダイアログ）なので、そこへ揃えます。
	 */
	import { invoke } from '@tauri-apps/api/core';
	import { onMount } from 'svelte';

	import FailureNote from '$lib/components/FailureNote.svelte';
	import { i18n } from '$lib/i18n/i18n.svelte';
	import { reportText, type ReportFacts } from '$lib/report';
	import { shownFailure, type ShownFailure } from '$lib/screen-failure';
	import { updater } from '$lib/update/updater.svelte';

	interface Props {
		onClose: () => void;
	}
	let { onClose }: Props = $props();

	const REPO_URL = 'https://github.com/meta-taro/sshboard';

	let version = $state('—');

	onMount(async () => {
		try {
			version = await invoke<string>('app_version');
		} catch {
			// Tauri の外では取れません。**「—」のままにして、誤りを出しません。**
		}
	});

	/**
	 * 手で更新を確かめる。
	 *
	 * 調べるのは起動時の 1 回だけ（D34）でした。**この道具は繋ぎっぱなしで使う**ので、
	 * 起動の間隔がいちばん長く、**何日も気づけません。**取りに来られる口を 1 つ置きます。
	 *
	 * **押したらこの窓は閉じます。**知らせは画面の隅に出るので、
	 * 開いたままだと自分で隠してしまいます。
	 */
	function checkForUpdate() {
		updater.check(true);
		onClose();
	}

	/**
	 * **報告に貼る 4 行を写す**（案・4 枚目「版情報を写す」）。
	 *
	 * 報告に最初に要るのは版です（`about.alpha` にもそう書いてあります）。
	 * **画面には出ているのに写せませんでした** —— 目で読んで打ち直せば間違います。
	 *
	 * **利用者名は入りません。**実行体が `~` に落としたものを受け取り、
	 * ここでも落とします（`reportText`）—— **これは public リポの Issue へ
	 * 貼られる文**です（product-baseline §25）。
	 */
	let copied = $state(false);

	async function copyReport() {
		try {
			const facts = await invoke<ReportFacts>('report_facts');
			await navigator.clipboard.writeText(reportText(facts));
			copied = true;
			setTimeout(() => (copied = false), 2000);
		} catch (error: unknown) {
			// **写せないことを黙らない。**押したのに何も起きない、を作らない。
			failure = shownFailure(error, (key, vars) => i18n.t(key, vars));
		}
	}

	let failure = $state<ShownFailure | null>(null);

	function onKeydown(event: KeyboardEvent) {
		if (event.key === 'Escape') onClose();
	}
</script>

<svelte:window onkeydown={onKeydown} />

<div
	class="backdrop"
	role="presentation"
	onclick={(event) => {
		if (event.target === event.currentTarget) onClose();
	}}
>
	<div class="dialog" use:keepFocusInside role="dialog" aria-modal="true" aria-label={i18n.t('about.title')}>
		<header class="head">
			<h2>{i18n.t('about.title')}</h2>
		</header>

		<dl class="meta">
			<dt>{i18n.t('about.version')}</dt>
			<dd class="mono">{version}</dd>
			<dt>{i18n.t('about.repo')}</dt>
			<dd class="mono">{REPO_URL}</dd>
		</dl>

		<p class="note">{i18n.t('about.alpha')}</p>

		{#if failure}
			<FailureNote {failure} />
		{/if}

		<div class="actions">
			<!-- **報告に貼る 4 行。**打ち直させない（案・4 枚目）。 -->
			<button type="button" onclick={() => void copyReport()}>
				{copied ? i18n.t('about.copied') : i18n.t('about.copy')}
			</button>
			<button type="button" onclick={checkForUpdate}>{i18n.t('update.check')}</button>
			<button type="button" class="cta" onclick={onClose}>{i18n.t('about.close')}</button>
		</div>
	</div>
</div>

<style>
	.backdrop {
		position: fixed;
		inset: 0;
		z-index: 70;
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 1.5rem;
		background: rgb(0 0 0 / 40%);
	}

	.dialog {
		width: min(30rem, 92vw);
		padding: 1.1rem;
		background: var(--surface);
		border: 0;
		border-radius: var(--r-shell);
		box-shadow: var(--shell-ring), var(--lift-3);
	}

	.head h2 {
		margin: 0.7rem 0 0;
		font-size: 1rem;
		font-weight: 600;
	}

	.meta {
		display: grid;
		grid-template-columns: auto 1fr;
		gap: 0.3rem 0.9rem;
		margin: 0.7rem 0 0;
	}

	.meta dt {
		font-size: var(--text-sm);
		font-weight: 600;
		letter-spacing: 0.04em;
		text-transform: uppercase;
		color: var(--fg-faint);
		align-self: center;
	}

	.meta dd {
		margin: 0.7rem 0 0;
		font-size: 0.82rem;
		overflow-wrap: anywhere;
	}

	.mono {
		font-family: var(--font-mono);
	}

	/* **写せなかった理由を出す。**押したのに何も起きない、を作らない。 */

	.note {
		margin: 0.7rem 0 0;
		font-size: var(--text-control);
		color: var(--fg-muted);
		line-height: 1.6;
	}

	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 0.4rem;
	}

	/*
	 * **釦の形を、ほかの窓と揃える**（2026-12-04・オーナーの指摘）。
	 * ここだけ付け忘れていて、ブラウザの既定（高さ 21px）のまま小さく出ていました。
	 */
	button {
		display: inline-flex;
		align-items: center;
		height: var(--control-h);
		padding: 0 12px;
		border: 0;
		border-radius: var(--r-pill);
		background: var(--shell-bg);
		box-shadow: inset 0 0 0 1px var(--hairline-strong);
		color: var(--fg);
		font: inherit;
		font-size: var(--text-control);
		white-space: nowrap;
		cursor: pointer;
	}

	button.cta {
		background: var(--accent-soft);
		color: var(--accent);
		box-shadow: inset 0 0 0 1px var(--accent);
		font-weight: 600;
	}

</style>
