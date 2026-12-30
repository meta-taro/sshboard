<script lang="ts" module>
	/**
	 * **6 桁の用途。**走らせる許可・新しい操作の登録・保存したパスワードを使う許可は、
	 * 認証アプリの別の項目です。ある項目の数字は、ほかの項目を通しません。
	 */
	export type RemotePurpose = 'run' | 'register' | 'password';
	/** 用途ごとの 1 行。`label` は認証アプリに出る名前（実行体が決めます）。 */
	export type RemoteEntry = { purpose: RemotePurpose; label: string; paired: boolean };
	/** 実行体の `RemoteSetup` と対。**QR と、手で打つときの種。**どの用途のものかも持ちます。 */
	export type RemoteSetup = {
		purpose: RemotePurpose;
		label: string;
		qrSvg: string;
		manual: string;
	};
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
	 *
	 * **項目は用途ごとに 3 つ**あります（走らせる・登録する・保存したパスワードを使う）。6 桁は「人が答えた」ことしか言えず、
	 * 何に答えたかは言えないので、種が 1 つだと、走らせるために伝えた数字で
	 * 別の操作を登録できてしまいます。人がどちらの数字を読むかを選べるように、
	 * 認証アプリでの名前ごと、別々に並べます。
	 */
	import { keepFocusInside, safeFocus } from '$lib/dialog-focus';
	import FailureNote from '$lib/components/FailureNote.svelte';
	import { i18n } from '$lib/i18n/i18n.svelte';
	import type { ShownFailure } from '$lib/screen-failure';

	interface Props {
		entries: RemoteEntry[];
		setup: RemoteSetup | null;
		/** 断られた理由。**短い文と、畳んでおく詳細**（文だけでも受けます）。 */
		failure: ShownFailure | string | null;
		onBegin: (purpose: RemotePurpose) => void;
		onConfirm: (code: string) => void;
		onRemove: (purpose: RemotePurpose) => void;
		onClose: () => void;
	}
	let { entries, setup, failure, onBegin, onConfirm, onRemove, onClose }: Props = $props();

	const failureShown = $derived<ShownFailure | null>(
		typeof failure === 'string' ? { text: failure, detail: null } : failure
	);

	const anyPaired = $derived(entries.some((entry) => entry.paired));

	let typed = $state('');
	/** 認証アプリは「005 924」と区切って見せる。空白は落として数える。 */
	const digits = $derived(typed.replace(/\s/g, ''));
	const ready = $derived(/^\d{6}$/.test(digits));

	function confirm() {
		if (ready) onConfirm(digits);
	}

	let codeField = $state<HTMLInputElement | null>(null);

	// 合わなかったら、同じ QR のまま、空の欄から打ち直せるようにする。
	// 認証アプリの数字はその間にも変わるので、古い数字を残しておくと消す手間が増える。
	$effect(() => {
		if (!failure || !setup || !codeField) return;
		typed = '';
		codeField.focus();
	});

	function onKeydown(event: KeyboardEvent) {
		if (event.key === 'Escape') onClose();
	}
</script>

<svelte:window onkeydown={onKeydown} />

<div
	class="backdrop"
	role="presentation"
	onclick={(event) => {
		// QR を出している間は、外を押しても閉じない。認証アプリへ目を移した拍子に
		// 外を押すと、読ませた種が捨てられ、アプリに入れた項目が使えなくなるため。
		if (event.target === event.currentTarget && !setup) onClose();
	}}
>
	<div class="dialog" use:keepFocusInside role="dialog" aria-modal="true" aria-label={i18n.t('remote.title')}>
		<header class="head">
			<h2>{i18n.t('remote.title')}</h2>
		</header>

		{#if setup}
			<!-- **どちらの用途の QR か**を、読ませる前に言う。アプリでの名前も同じ文字で見せる。 -->
			<div class="which">
				<h3>{i18n.t(`remote.${setup.purpose}.title`)}</h3>
				<p class="app-name">
					<span>{i18n.t('remote.appName')}</span>
					<code>{setup.label}</code>
				</p>
			</div>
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
					bind:this={codeField}
					onkeydown={(event) => {
						if (event.key === 'Enter') confirm();
					}}
				/>
				<button type="button" class="cta" disabled={!ready} onclick={confirm}>
					{i18n.t('remote.confirm')}
				</button>
			</div>
		{:else}
			<p class="state">
				{i18n.t(anyPaired ? 'remote.registered' : 'remote.notRegistered')}
			</p>
			{#each entries as entry (entry.purpose)}
				<section class="entry" data-purpose={entry.purpose}>
					<div class="entry-head">
						<h3>{i18n.t(`remote.${entry.purpose}.title`)}</h3>
						<span class="badge" class:on={entry.paired}>
							{i18n.t(entry.paired ? 'remote.paired' : 'remote.notPaired')}
						</span>
					</div>
					<p class="about">{i18n.t(`remote.${entry.purpose}.about`)}</p>
					<p class="app-name">
						<span>{i18n.t('remote.appName')}</span>
						<code>{entry.label}</code>
					</p>
					<div class="row">
						{#if entry.paired}
							<button type="button" onclick={() => onRemove(entry.purpose)}>
								{i18n.t('remote.remove')}
							</button>
							<button type="button" onclick={() => onBegin(entry.purpose)}>
								{i18n.t('remote.again')}
							</button>
						{:else}
							<button type="button" class="cta" onclick={() => onBegin(entry.purpose)}>
								{i18n.t('remote.start')}
							</button>
						{/if}
					</div>
				</section>
			{/each}
			<p class="note">{i18n.t('remote.pick')}</p>
		{/if}

		{#if failureShown}
			<FailureNote failure={failureShown} />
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

	.entry,
	.which {
		padding: 0.7rem 0.8rem;
		border-radius: var(--r-control);
		background: var(--surface-2);
	}

	.entry > :global(* + *),
	.which > :global(* + *) {
		margin-top: 0.45rem;
	}

	.entry-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 0.5rem;
	}

	h3 {
		margin: 0;
		font-size: var(--text-control);
		font-weight: 600;
		color: var(--fg);
	}

	.badge {
		flex: 0 0 auto;
		padding: 0 8px;
		border-radius: var(--r-pill);
		box-shadow: inset 0 0 0 1px var(--hairline-strong);
		font-size: var(--text-control);
		color: var(--fg-muted);
		white-space: nowrap;
	}

	.badge.on {
		box-shadow: inset 0 0 0 1px var(--accent);
		color: var(--accent);
	}

	.about,
	.app-name {
		margin: 0;
		font-size: var(--text-control);
		color: var(--fg-muted);
		line-height: 1.6;
	}

	.app-name code {
		margin-left: 0.3rem;
		font-family: var(--font-mono);
		color: var(--fg);
	}

	.note,
	.manual-label {
		margin: 0;
		font-size: var(--text-control);
		color: var(--fg-muted);
		line-height: 1.6;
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
