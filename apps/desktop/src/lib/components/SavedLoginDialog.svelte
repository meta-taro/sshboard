<script lang="ts" module>
	import { keepFocusInside } from '$lib/dialog-focus';
	/** 実行体の `LoginUseAsk` と対。**パスワードも、その長さも入っていません。** */
	export type SavedLoginAsk = {
		/**
		 * **この問いの番号。**答えは、この番号と一緒に実行体へ返します
		 * （問いが入れ替わったあとに届いた答えを、別の問いに効かせないため）。
		 */
		askId: number;
		/** 使う項目の題。 */
		title: string;
		/** 端末へ打つのか、パスワード待ちの操作の問いへ答えるのか。 */
		target: 'console' | 'operation';
		/** 打つ先の接続（識別子だけ）。 */
		connection: string;
		console: number | null;
		operation: string | null;
		/** その操作が実際に打つ文字列。 */
		runs: string | null;
		/** 打ったあとに Enter も打つか。 */
		submit: boolean;
		/** その端末の最後の行。 */
		lastLine: string | null;
	};
</script>

<script lang="ts">
	/**
	 * **AI が保存したパスワードを使いたいと言っている。**使うたびに、ここで確かめます。
	 *
	 * AI は中身を読みません。許可すると、実行体が AI の握っている端末へ直接打ち、
	 * AI には「打った」ことだけが返ります。
	 *
	 * ここで守っていること。
	 *
	 * - **何を・どこへ**を読ませる（題・接続・端末。操作なら、走る中身も）
	 * - **その端末の最後の行を見せる。**パスワードを聞いている所でなければ、
	 *   打った字はコマンドとして入り、読める形で残ります。止められるのは、ここの人だけです
	 * - **既定は「使わない」側。**焦点はそちら・Escape は断る・背景を押しても閉じない
	 *   （人が始めていない問いなので、ほかの許可の窓と同じ作法です）
	 * - **「今後も許可」は置かない。**毎回確かめます
	 * - **閉じていたら使えない。**その場で開ける欄を出します（画面の「パスワード」と同じ欄）
	 * - **パスワードは、この窓に渡されていません。**出しようがありません
	 */
	import Icon from '$lib/components/Icon.svelte';
	import { i18n } from '$lib/i18n/i18n.svelte';
	import type { VaultStatus } from '$lib/vault/vault';
	import '$lib/styles/vault.css';

	import VaultUnlock from './VaultUnlock.svelte';
	import WaitingFor from './WaitingFor.svelte';

	interface Props {
		ask: SavedLoginAsk;
		/** 接続の名前（人が付けたもの）。無ければ識別子を出します。 */
		connectionName?: string;
		/** パスワード管理の状態。**まだ読めていなければ null**（押せば、実行体が確かめます）。 */
		status: VaultStatus | null;
		failure: string | null;
		/** 答えを送っている最中。 */
		busy: boolean;
		onUse: () => void;
		onDeny: () => void;
		onUnlocked: () => void;
		onUnlockFail: (error: unknown) => void;
	}
	let {
		ask,
		connectionName,
		status,
		failure,
		busy,
		onUse,
		onDeny,
		onUnlocked,
		onUnlockFail
	}: Props = $props();

	const locked = $derived(status !== null && !status.unlocked);

	let denyButton: HTMLButtonElement | undefined = $state();

	// **焦点は「使わない」に置く。**開いた勢いで Enter を打っても、使ったことになりません。
	$effect(() => {
		denyButton?.focus();
	});

	/** 閉じているあいだ・答えを送っている最中は、押しても進めません（釦の無効化だけに頼らない）。 */
	function use() {
		if (locked || busy) return;
		onUse();
	}

	function onKeydown(event: KeyboardEvent) {
		// **Escape は「使わない」。**黙って消さず、答えとして扱います。
		if (event.key === 'Escape') {
			event.preventDefault();
			onDeny();
		}
	}
</script>

<svelte:window onkeydown={onKeydown} />

<!-- **背景を押しても閉じません。**人が始めていない問いを、誤操作で消させない。 -->
<div class="backdrop" role="presentation">
	<div
		class="dialog consent"
		use:keepFocusInside role="alertdialog"
		aria-modal="true"
		aria-label={i18n.t('savedLogin.title')}
	>
		<header>
			<h2><Icon name="lock" size={18} /> {i18n.t('savedLogin.title')}</h2>
		</header>
		<WaitingFor />

		<dl class="facts">
			<div>
				<dt>{i18n.t('savedLogin.entry')}</dt>
				<dd class="entry">{ask.title}</dd>
			</div>
			<div>
				<dt>{i18n.t('savedLogin.on')}</dt>
				<dd>
					<!-- 接続の名前は、伏せて撮るときに伏せます。 -->
					<strong data-secret>{connectionName ?? ask.connection}</strong>
					{#if ask.target === 'console' && ask.console !== null}
						<span class="where">{i18n.t('savedLogin.console', { n: ask.console })}</span>
					{:else if ask.target === 'operation'}
						<span class="where">{i18n.t('savedLogin.operation')}</span>
					{/if}
				</dd>
			</div>
		</dl>

		{#if ask.target === 'operation'}
			<p class="what">{ask.operation}</p>
			<pre class="runs">{ask.runs}</pre>
			<p class="note">{i18n.t('savedLogin.operation.note')}</p>
		{:else}
			{#if ask.lastLine}
				<p class="label">{i18n.t('savedLogin.lastLine')}</p>
				<!-- 端末の中身なので、伏せて撮るときに伏せます。 -->
				<pre class="runs" data-secret>{ask.lastLine}</pre>
			{/if}
			<p class="check"><Icon name="warning" size={15} /> {i18n.t('savedLogin.check')}</p>
			<p class="note">
				{i18n.t(ask.submit ? 'savedLogin.submit.yes' : 'savedLogin.submit.no')}
			</p>
		{/if}

		<p class="note">{i18n.t('savedLogin.body')}</p>

		{#if locked && status}
			<!-- **解錠の欄。**打つものが入るので、面ごと伏せる所に置きます。 -->
			<!-- `vault` は、画面の「パスワード」と同じ欄と釦の形を借りるための印です。 -->
			<div class="unlock vault" data-secret-area>
				<p class="locked">{i18n.t('savedLogin.locked')}</p>
				{#if status.hasFactor}
					<VaultUnlock {status} onunlocked={onUnlocked} onfail={onUnlockFail} />
				{/if}
			</div>
		{/if}

		{#if failure}
			<p class="failure" role="alert">{failure}</p>
		{/if}

		<p class="note once">{i18n.t('savedLogin.once')}</p>

		<div class="actions">
			<button type="button" bind:this={denyButton} onclick={onDeny}>
				{i18n.t('savedLogin.deny')}
			</button>
			<button type="button" class="cta" disabled={locked || busy} onclick={use}>
				{i18n.t('savedLogin.use')}
			</button>
		</div>
	</div>
</div>

<style>
	.backdrop {
		position: fixed;
		inset: 0;
		/* **操作の問い（80）より手前。**パスワード待ちの操作の問いの上に、この確かめが出ます。 */
		z-index: 85;
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 1.5rem;
		background: rgb(0 0 0 / 45%);
	}

	.dialog {
		width: min(34rem, 92vw);
		padding: 1.1rem;
		background: var(--surface);
		/* **色だけを手がかりにしない**（DESIGN.md）。枠でも分かるようにします。 */
		border: 1px solid var(--warning, var(--hairline-strong));
		border-radius: var(--r-shell);
		box-shadow: var(--lift-3);
	}

	/* 題字は普通の行の流れに置く（ほかの許可の窓と同じ。flex にすると 2 行目が本文に重なる）。 */
	header h2 {
		margin: 0;
		font-size: var(--consent-title);
		font-weight: 600;
		display: block;
	}

	header h2 :global(svg) {
		vertical-align: -0.125em;
		margin-right: 0.35rem;
	}

	.facts {
		margin: 0.8rem 0 0;
		padding: 0.7rem 0.8rem;
		border-radius: var(--r-control);
		background: var(--surface-2);
	}

	.facts > div + div {
		margin-top: 0.45rem;
	}

	dt {
		font-size: var(--text-control);
		color: var(--fg-muted);
	}

	dd {
		margin: 0.1rem 0 0;
		font-size: var(--consent-text);
		color: var(--fg);
		overflow-wrap: anywhere;
	}

	.entry {
		font-weight: 600;
	}

	.where {
		margin-left: 0.5rem;
		font-family: var(--font-mono);
		color: var(--fg-muted);
	}

	.what {
		margin: 0.7rem 0 0;
		font-family: var(--font-mono);
		font-size: var(--consent-text);
		font-weight: 600;
		overflow-wrap: anywhere;
	}

	.label {
		margin: 0.7rem 0 0;
		font-size: var(--text-control);
		color: var(--fg-muted);
	}

	.runs {
		margin: 0.3rem 0 0;
		padding: 0.5rem 0.6rem;
		border-radius: var(--r-control);
		background: var(--surface-2);
		font-family: var(--font-mono);
		font-size: var(--text-control);
		color: var(--fg);
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}

	.check {
		margin: 0.7rem 0 0;
		font-size: var(--consent-text);
		font-weight: 600;
		color: var(--fg);
		line-height: 1.6;
	}

	.check :global(svg) {
		vertical-align: -0.15em;
		margin-right: 0.2rem;
		color: var(--warning);
	}

	.note {
		margin: 0.6rem 0 0;
		font-size: var(--consent-text);
		color: var(--fg-muted);
		line-height: 1.6;
	}

	.unlock {
		margin-top: 0.8rem;
		padding: 0.7rem 0.8rem;
		border-radius: var(--r-control);
		box-shadow: inset 0 0 0 1px var(--hairline-strong);
	}

	/*
	 * **解錠の欄は、画面の「パスワード」の入口と同じ部品。**ここでは窓の中に収めるので、
	 * 札の形（影・余白）と、入口の見出し（「閉じています」「解錠すると項目が見えます」）は出しません
	 * —— 閉じていることは、すぐ上で言っています。
	 */
	.unlock :global(.vault-card) {
		width: 100%;
		padding: 0;
		background: transparent;
		box-shadow: none;
	}

	.unlock :global(.vault-card > h2),
	.unlock :global(.vault-card > h2 + .vault-dim) {
		display: none;
	}

	.locked {
		margin: 0 0 0.5rem;
		font-size: var(--consent-text);
		font-weight: 600;
		color: var(--fg);
	}

	.failure {
		margin: 0.6rem 0 0;
		font-size: var(--consent-text);
		color: var(--danger);
	}

	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 0.5rem;
	}

	.actions button:disabled {
		opacity: 0.5;
		cursor: default;
	}
</style>
