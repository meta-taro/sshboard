<script lang="ts" module>
	/** 実行体の `RemoteSetup` と対。**QR と、手で打つときの種。** */
	export type RemoteSetup = { qrSvg: string; manual: string };
</script>

<script lang="ts">
	/**
	 * **出先の許可（6 桁）の登録**（2026-12-04・オーナーの決定）。
	 *
	 * 出先で画面のボタンを押せないと、作業がそこで止まります。
	 * 机の前で 1 回、スマホの認証アプリに QR を読ませておけば、
	 * 出先では RC の会話に 6 桁を打ち返すだけで許可が通ります。
	 *
	 * **画面の指示どおりに進めれば済む**形にしています（①読む ②打つ）。
	 * 登録のあいだ、実行体は画面の撮影を断ります（QR に種が写っているため）。
	 */
	import { safeFocus } from '$lib/dialog-focus';
	import { i18n } from '$lib/i18n/i18n.svelte';

	interface Props {
		registered: boolean;
		setup: RemoteSetup | null;
		failure: string | null;
		onBegin: () => void;
		onConfirm: (code: string) => void;
		onRemove: () => void;
		onClose: () => void;
	}
	let { registered, setup, failure, onBegin, onConfirm, onRemove, onClose }: Props = $props();

	let typed = $state('');
	/** 認証アプリは「005 924」と区切って見せる。空白は落として数える。 */
	const digits = $derived(typed.replace(/\s/g, ''));
	const ready = $derived(/^\d{6}$/.test(digits));

	function confirm() {
		if (ready) onConfirm(digits);
	}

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
	<div class="dialog" role="dialog" aria-modal="true" aria-label={i18n.t('remote.title')}>
		<header class="head">
			<h2>{i18n.t('remote.title')}</h2>
		</header>

		{#if setup}
			<p class="step">{i18n.t('remote.step1')}</p>
			<!-- **種そのもの。**撮影の伏せ字に乗せます（実行体も、この間は撮影を断ります）。 -->
			<div class="seed" data-secret-area>
				<!-- eslint-disable-next-line svelte/no-at-html-tags -- 実行体が qrcode で描いた SVG。人の入力は入らない -->
				<div class="qr">{@html setup.qrSvg}</div>
				<p class="manual-label">{i18n.t('remote.manual')}</p>
				<code class="manual">{setup.manual}</code>
			</div>
			<p class="step">{i18n.t('remote.step2')}</p>
			<div class="confirm">
				<input
					type="text"
					inputmode="numeric"
					autocomplete="one-time-code"
					maxlength="7"
					aria-label={i18n.t('remote.codeLabel')}
					placeholder="000000"
					bind:value={typed}
					onkeydown={(event) => {
						if (event.key === 'Enter') confirm();
					}}
				/>
				<button type="button" class="cta" disabled={!ready} onclick={confirm}>
					{i18n.t('remote.confirm')}
				</button>
			</div>
		{:else if registered}
			<p class="state">{i18n.t('remote.registered')}</p>
			<div class="row">
				<button type="button" onclick={onRemove}>{i18n.t('remote.remove')}</button>
				<button type="button" onclick={onBegin}>{i18n.t('remote.again')}</button>
			</div>
		{:else}
			<p class="state">{i18n.t('remote.notRegistered')}</p>
			<button type="button" class="cta" onclick={onBegin}>{i18n.t('remote.start')}</button>
		{/if}

		{#if failure}
			<p class="failure" role="alert">{failure}</p>
		{/if}

		<p class="note">{i18n.t('remote.help')}</p>

		<div class="actions">
			<!-- **焦点は「閉じる」に置く。**開いた勢いの Enter で、何も変えない。 -->
			<button type="button" use:safeFocus onclick={onClose}>{i18n.t('about.close')}</button>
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
		width: min(32rem, 92vw);
		max-height: calc(100vh - 3rem);
		overflow-y: auto;
		padding: 1.1rem;
		background: var(--surface);
		border: 0;
		border-radius: var(--r-shell);
		box-shadow: var(--shell-ring), var(--lift-3);
	}

	.dialog > :global(* + *) {
		margin-top: 0.7rem;
	}

	.head h2 {
		margin: 0;
		font-size: 1rem;
		font-weight: 600;
	}

	.state,
	.step {
		margin: 0;
		font-size: var(--text-control);
		color: var(--fg);
		line-height: 1.6;
	}

	.note,
	.manual-label {
		margin: 0;
		font-size: var(--text-control);
		color: var(--fg-muted);
		line-height: 1.6;
	}

	.failure {
		margin: 0;
		font-size: var(--text-control);
		color: var(--danger);
	}

	.seed {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 0.4rem;
		padding: 0.8rem;
		border-radius: var(--r-control);
		background: var(--surface-2);
	}

	/* **QR は白地に黒で描く**（暗い見た目でも、カメラが読めるように）。 */
	.qr {
		width: 200px;
		height: 200px;
		background: #fff;
	}

	.qr :global(svg) {
		width: 100%;
		height: 100%;
	}

	.manual {
		font-family: var(--font-mono);
		font-size: var(--text-control);
		color: var(--fg);
		word-break: break-all;
		text-align: center;
	}

	.confirm,
	.row {
		display: flex;
		gap: 0.5rem;
	}

	input {
		flex: 1 1 auto;
		min-width: 0;
		height: var(--control-h);
		padding: 0 10px;
		border: 0;
		border-radius: var(--r-control);
		background: var(--surface-2);
		box-shadow: inset 0 0 0 1px var(--hairline-strong);
		color: var(--fg);
		font-family: var(--font-mono);
		font-size: var(--text-control);
		letter-spacing: 0.15em;
	}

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

	button:disabled {
		opacity: 0.5;
		cursor: default;
	}

	button.cta {
		background: var(--accent-soft);
		color: var(--accent);
		box-shadow: inset 0 0 0 1px var(--accent);
		font-weight: 600;
	}

	.actions {
		display: flex;
		justify-content: flex-end;
	}
</style>
