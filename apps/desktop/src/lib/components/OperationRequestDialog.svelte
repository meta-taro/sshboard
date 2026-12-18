<script lang="ts">
	import { keepFocusInside } from '$lib/dialog-focus';
	/**
	 * **AI が状態を変える操作を走らせたい**（D45 / D47 / Issue #17）。
	 *
	 * `ConsoleRequestDialog`（端末の許可）と同じ形ですが、**違いが 1 つ**あります。
	 * **何が走るのかを、そのまま見せます。**
	 *
	 * > 「AI が doko001 で restart-httpd を実行したいと言っています
	 * >    **実行される内容: sudo systemctl restart httpd**」
	 *
	 * id だけでは答えられません。**`operations.toml` に書いた本人でも、
	 * 半年後には何を書いたか覚えていない**からです。
	 *
	 * ここで守っていること。
	 *
	 * - **既定は「断る」側。**Enter や Escape で勝手に許可されない
	 * - **1 回の許可で 1 回だけ。**釦の文言にもそう書きます
	 * - **接続先は出しません**（PRD §8）。出すのは操作の id と、打つ文字列だけ
	 * - **背景を押しても閉じません。**人が始めていない問いを、誤操作で消させない
	 *
	 * ## パスワード欄（D48 / Issue #19）
	 *
	 * `become = "ask"` の接続では、**ここが root へ届く唯一の道**です。
	 *
	 * > **AI 側から root 領域を読む道が、現時点でゼロです。**
	 *
	 * **保存しません。**この 1 回のために持ち、走った瞬間に捨てます。
	 * 画面から出て行くのは `operation_answer` の 1 回だけで、
	 * **記録にも帯にも端末の面にも流れません**（`Engine::answer_operation`）。
	 *
	 * **`needsSecret` が false のときは欄ごと出しません。**
	 * 要らないのに毎回パスワードを聞かれたら、人は使うのをやめます。
	 */
	import Icon from '$lib/components/Icon.svelte';
	import { i18n } from '$lib/i18n/i18n.svelte';
	import WaitingFor from './WaitingFor.svelte';

	interface Props {
		/** 操作の識別子。**人が `operations.toml` に書いたもの。** */
		id: string;
		/** 実際にサーバーで走る文字列。 */
		runs: string;
		/**
		 * **この 1 回のためのパスワードが要るか**（D48）。
		 * `become = "ask"` の接続で `sudo` を打つときだけ true になります。
		 */
		needsSecret?: boolean;
		/**
		 * **どの接続で走るか**（識別子だけ・2026-10-26）。
		 * 2 本開いていると、人はどちらで許すのか分かりませんでした。
		 */
		connection?: string;
		/** 入れたものは**そのまま engine へ渡り、走った瞬間に捨てられます。** */
		onAllow: (secret?: string) => void;
		onDeny: () => void;
		/**
		 * **外すまで許可する**（D47 改・2026-10-26）。渡されたときだけ釦を出します。
		 * **パスワードの要る問いにも出します**（2026-11-16）。入れたものは
		 * アプリを閉じるまで実行体が覚え、ディスクには書きません。
		 */
		onAllowStanding?: (secret?: string) => void;
	}
	let { id, runs, needsSecret = false, connection, onAllow, onDeny, onAllowStanding }: Props =
		$props();

	let denyButton: HTMLButtonElement | undefined = $state();
	let secretField: HTMLInputElement | undefined = $state();
	let secret = $state('');

	// **焦点は「断る」に置く。**開いた勢いで Enter を打っても、許可になりません。
	//
	// **パスワードを聞くときも同じです。**入力欄へ先に飛ばすと、
	// 人は**何を許すのかを読む前に打ち始めます。**読ませてから打たせます。
	$effect(() => {
		denyButton?.focus();
	});

	/**
	 * 入れたものを取り出して欄を空にする。**空欄なら欄へ戻して null。**
	 * 空のまま渡すと、サーバー側で「パスワードがありません」に落ちるだけで、
	 * **人には何が起きたか分かりません。**
	 */
	function takeSecret(): { typed: string | undefined } | null {
		if (needsSecret && secret.length === 0) {
			secretField?.focus();
			return null;
		}
		const typed = needsSecret ? secret : undefined;
		// **画面からも消す。**渡したあとに残しておく理由がありません。
		secret = '';
		return { typed };
	}

	function allow() {
		const taken = takeSecret();
		if (taken) onAllow(taken.typed);
	}

	function allowStanding() {
		const taken = takeSecret();
		if (taken) onAllowStanding?.(taken.typed);
	}

	/** Enter で進む先。**手間を減らす側（外すまで許可）**が在ればそちら。 */
	function primary() {
		if (onAllowStanding) allowStanding();
		else allow();
	}

	function onKeydown(event: KeyboardEvent) {
		// **Escape は「断る」。**黙って消さず、答えとして扱います。
		if (event.key === 'Escape') {
			event.preventDefault();
			secret = '';
			onDeny();
		}
	}
</script>

<svelte:window onkeydown={onKeydown} />

<div class="backdrop" role="presentation">
	<div
		class="dialog consent"
		use:keepFocusInside role="alertdialog"
		aria-modal="true"
		aria-label={i18n.t('operation.request.title')}
	>
		<header>
			<h2><Icon name="warning" size={18} /> {i18n.t('operation.request.title')}</h2>
		</header>
		<!-- **何分待たせているか**（2026-12-07）。気づかれない問いを、待ち時間で読めるようにする。 -->
		<WaitingFor />

		<p class="what">{id}</p>
		{#if connection}
			<!-- **どこで走るか。**接続先なので伏せられる印を付けます（禁止事項 4）。 -->
			<p class="on">
				<span>{i18n.t('operation.request.on')}</span>
				<strong data-secret>{connection}</strong>
			</p>
		{/if}
		<p class="lead">{i18n.t('operation.request.body')}</p>

		<!--
			**打つものを、そのまま出す。**丸めたり要約したりしません ——
			**要約した時点で、人は何を許したのか分からなくなります。**
		-->
		<pre class="runs">{runs}</pre>

		<p class="note">{i18n.t('operation.request.note')}</p>

		{#if needsSecret}
			<!--
				**`become = "ask"` のときだけ出します**（D48 / Issue #19）。
				**保存しません。**この 1 回のためだけに持ちます。
			-->
			<label class="secret">
				<span>{i18n.t('operation.request.secret')}</span>
				<input
					bind:this={secretField}
					bind:value={secret}
					type="password"
					autocomplete="off"
					spellcheck="false"
					onkeydown={(event) => {
						// **Enter で許可します。**打ち終えた指がそのまま進めるように。
						if (event.key === 'Enter') {
							event.preventDefault();
							primary();
						}
					}}
				/>
			</label>
			<p class="note">{i18n.t('operation.request.secret.note')}</p>
		{/if}

		{#if onAllowStanding}
			<!-- **押す前に、どこまで効くかを言う。**別の接続には付いてこない。 -->
			<p class="note">{i18n.t('operation.request.standing.note')}</p>
		{/if}

		<div class="actions">
			<button type="button" bind:this={denyButton} onclick={onDeny}>
				{i18n.t('operation.request.deny')}
			</button>
			<button type="button" class:cta={!onAllowStanding} onclick={allow}>
				{i18n.t('operation.request.allow')}
			</button>
			{#if onAllowStanding}
				<!-- **主の釦。**人の手間を減らすのがこの製品の目的なので（2026-11-16）。 -->
				<button type="button" class="cta" onclick={allowStanding}>
					{i18n.t('operation.request.standing')}
				</button>
			{/if}
		</div>
	</div>
</div>

<style>
	.on {
		display: flex;
		gap: 0.5rem;
		align-items: baseline;
		margin: 0;
		font-size: var(--consent-text);
		color: var(--fg-muted);
	}

	.on strong {
		font-family: var(--font-mono);
		color: var(--fg);
	}

	.backdrop {
		position: fixed;
		inset: 0;
		/* **いちばん手前。**答えるまで、他の操作へ進ませない。 */
		z-index: 85;
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 1.5rem;
		background: rgb(0 0 0 / 45%);
	}

	.dialog {
		width: min(36rem, 92vw);
		padding: 1.1rem;
		background: var(--surface);
		/* **色だけを手がかりにしない**（DESIGN.md）。枠でも分かるように。 */
		border: 1px solid var(--warning, var(--hairline-strong));
		border-radius: var(--r-shell);
		box-shadow: var(--lift-3);
	}


	/*
	 * **flex を使いません**（2026-09-18 に実機で踏み、2026-09-21 に本当の原因が分かりました）。
	 *
	 * 題字が 2 行になると、**2 行目が本文へ重なっていました**（英語のみ）。
	 * `align-items: center` を `flex-start` に変えても直りませんでした ——
	 * **WebKit では、flex 容器の高さが中身に追いつかない場面がある**ためです
	 * （接続タブの名前が切れたのと同じ族）。
	 *
	 * **アイコンを題字の中へ入れて、普通の行の流れにします。**
	 * 行が増えれば高さも増える —— **ここは仕組みで保証されます。**
	 *
	 * **読めない同意は、同意ではありません。**
	 */
	header h2 {
		margin: 0;
		font-size: var(--consent-title);
		font-weight: 600;
		/* アイコンを文字と同じ行に置く（`Icon` は inline-block） */
		display: block;
	}

	header h2 :global(svg) {
		vertical-align: -0.125em;
		margin-right: 0.35rem;
	}

	.what {
		margin: 0.7rem 0 0;
		font-family: var(--font-mono);
		font-size: var(--consent-text);
	}

	.lead,
	.note {
		margin: 0.7rem 0 0;
		font-size: var(--consent-text);
		color: var(--fg-muted);
		line-height: 1.6;
	}

	/* **打つものは、折り返してでも全部見せる。**隠すと判断できません。 */
	.runs {
		margin: 0.7rem 0 0;
		padding: 0.6rem 0.7rem;
		background: var(--surface-2);
		border: 0;
		border-radius: var(--r-item, 6px);
		font-family: var(--font-mono);
		font-size: var(--consent-text);
		line-height: 1.5;
		white-space: pre-wrap;
		word-break: break-all;
		box-shadow: inset 0 0 0 1px var(--hairline);
	}

	/* **欄は広く取る。**打ったものが見えない入力なので、狭いと不安になります。 */
	.secret {
		display: flex;
		flex-direction: column;
		gap: 0.3rem;
		font-size: var(--consent-text);
	}

	.secret input {
		padding: 0.45rem 0.55rem;
		background: var(--surface-2);
		color: var(--fg);
		border: 0;
		border-radius: var(--r-item, 6px);
		font-family: var(--font-mono);
		font-size: var(--text-body);
		box-shadow: inset 0 0 0 1px var(--hairline);
	}

	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 0.5rem;
	}

</style>
