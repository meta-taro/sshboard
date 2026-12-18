<script lang="ts">
	import { keepFocusInside } from '$lib/dialog-focus';
	/**
	 * **AI が端末を使いたいと言っている**（D42）。正面から聞きます。
	 *
	 * 実機の指摘（2026-09-06）:
	 *
	 * > AI に端末を渡すときに「止める」を押さないといけません。
	 * > これだと **AI からのアクションが分からない**ので、
	 * > 「AI が操作をするために許可しますか」みたいなアラートで人に気づかせないと。
	 *
	 * **［止める］を押させる形をやめました。**AI から頼み、人が答えます。
	 *
	 * ここで守っていること。
	 *
	 * - **既定は「断る」側。**開いた勢いで Enter を打っても許可になりません
	 * - **接続先も、AI が打とうとしている中身も出しません**（PRD §8）。
	 *   出すのは「AI が使いたい」という事実だけ
	 * - **背景を押しても閉じません。**許可の問いを、誤操作で消させない
	 */
	import Icon from '$lib/components/Icon.svelte';
	import { i18n } from '$lib/i18n/i18n.svelte';
	import WaitingFor from './WaitingFor.svelte';

	interface Props {
		onAllow: () => void;
		onDeny: () => void;
	}
	let { onAllow, onDeny }: Props = $props();

	let denyButton: HTMLButtonElement | undefined = $state();

	// **焦点は「断る」に置く。**開いた勢いで Enter を打っても、許可になりません。
	$effect(() => {
		denyButton?.focus();
	});

	function onKeydown(event: KeyboardEvent) {
		// **Escape は「断る」。**問いを黙って消さない — 答えとして扱います。
		if (event.key === 'Escape') {
			event.preventDefault();
			onDeny();
		}
	}
</script>

<svelte:window onkeydown={onKeydown} />

<!--
	**背景を押しても閉じません**（`PassphraseDialog` とはそこが違います）。
	あちらは人が自分で始めた操作の続きですが、こちらは**人が始めていない問い**です。
	誤って消すと、AI は待ち続け、人は問いがあったことすら知りません。
-->
<div class="backdrop" role="presentation">
	<div
		class="dialog consent"
		use:keepFocusInside role="alertdialog"
		aria-modal="true"
		aria-label={i18n.t('console.request.title')}
	>
		<header>
			<h2><Icon name="lock" size={18} /> {i18n.t('console.request.title')}</h2>
		</header>
		<!-- **何分待たせているか**（2026-12-07）。気づかれない問いを、待ち時間で読めるようにする。 -->
		<WaitingFor />

		<p class="note">{i18n.t('console.request.body')}</p>

		<div class="actions">
			<button type="button" bind:this={denyButton} onclick={onDeny}>
				{i18n.t('console.request.deny')}
			</button>
			<!--
				**飾りを置きません**（Issue #16）。以前はここに端末のアイコンを
				`size={13}` で置いていました。あの字形は「枠 ＋ 中に `>` と `_`」で、
				**小さすぎて中身が潰れ、外枠だけが残って □ に見えていました。**

				大きくする手もありますが、外します。

				- **［断る］には無いので、片方だけ飾りが付いているのが不揃いでした**
				- **ここは AI に端末を渡す唯一の同意ボタン**です。
				  判断の役に立たない飾りを置かない
				- 飾りが 1 つ減れば、**壊れようがなくなります**
			-->
			<button type="button" class="cta" onclick={onAllow}>
				{i18n.t('console.request.allow')}
			</button>
		</div>
	</div>
</div>

<style>
	.backdrop {
		position: fixed;
		inset: 0;
		/* **いちばん手前。**パスフレーズの問い（70）より上に置きます —
		   人が答えるまで、他の操作へ進ませない。 */
		z-index: 80;
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 1.5rem;
		background: rgb(0 0 0 / 45%);
	}

	.dialog {
		width: min(32rem, 92vw);
		padding: 1.1rem;
		background: var(--surface);
		/* **色だけを手がかりにしない**（DESIGN.md）。枠でも分かるようにします。 */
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

	.note {
		margin: 0.7rem 0 0;
		font-size: var(--consent-text);
		color: var(--fg-muted);
		line-height: 1.6;
	}

	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 0.5rem;
	}

</style>
