<!--
	**人の画面から、サーバーのファイル 1 つの名前を変える・消す**（Phase 2・2026-12-08）。

	上げる・落とす・作るはあったのに、消す・名前を変えるが無く、
	普通の SFTP クライアントでできることに端末が要りました。

	- **人は囲いで縛らない。**AI の書き込み先の外でも通ります（判定は Rust 側）
	- **消すのは、もう一度押してから。**サーバーにごみ箱は無く、戻せません
	- **打つのは名前だけ。**今見ている階層から動かしません（`newNameProblem`）
	- 宛先が既に在れば、Rust 側が断ります（**潰さない**）
	- ディレクトリは対象外（再帰で消すのは、間違えたときに失うものの幅が違う）
	- **権限を変える**は 8 進数 3〜4 桁だけ。今の権限を欄に入れてから出す。**AI には無い口**
-->
<script lang="ts">
	import { invoke } from '@tauri-apps/api/core';
	import { tick } from 'svelte';

	import { i18n } from '$lib/i18n/i18n.svelte';
	import { isComposingKey } from '$lib/ime';
	import { isFileMode } from '$lib/file-mode';
	import { newNameProblem } from '$lib/new-name';
	import { shownFailure } from '$lib/screen-failure';
	import { joinPath } from '$lib/session.svelte';

	interface Props {
		/**
		 * この一覧を読んだ接続。**操作はここへ名指しで送る。**
		 * 画面の宛先は AI も動かせるので、それに付いて行くと別の台で消える。
		 * 分からない（`null`）ときは、何も送らない。
		 */
		connection: string | null;
		/** いま見ているサーバー側の階層。 */
		dir: string;
		/** 選んでいるファイル 1 つの名前。 */
		name: string;
		disabled: boolean;
		ondone: (message: string) => void;
		/** 断られた理由。**表示の言語の文**と、畳んで出す元の文（無ければ `null`）。 */
		onfail: (error: string, detail: string | null) => void;
	}

	let { connection, dir, name, disabled, ondone, onfail }: Props = $props();

	type Mode = 'idle' | 'rename' | 'chmod' | 'confirm';
	/** 開いた釦。**やめたとき、焦点をここへ返す。** */
	type Opened = Exclude<Mode, 'idle'>;

	let mode = $state<Mode>('idle');
	let typed = $state('');
	let typedMode = $state('');
	/** 権限の欄を人が触ったか。**触ったあとは、遅れて届いた「今の権限」で上書きしない。** */
	let modeTouched = false;
	let busy = $state(false);

	let renameButton: HTMLButtonElement | undefined = $state();
	let chmodButton: HTMLButtonElement | undefined = $state();
	let deleteButton: HTMLButtonElement | undefined = $state();
	let renameField: HTMLInputElement | undefined = $state();
	let modeField: HTMLInputElement | undefined = $state();
	let cancelButton: HTMLButtonElement | undefined = $state();
	let openedBy: Opened | null = null;

	// **選び直したら、確かめ直す。**前のファイルの「消しますか」を残すと、
	// 見ていないファイルを 1 回の押下で消します。
	$effect.pre(() => {
		void connection;
		void dir;
		void name;
		mode = 'idle';
		typed = '';
		typedMode = '';
		openedBy = null;
	});

	const problem = $derived(newNameProblem(typed, name));
	const hint = $derived(
		problem === 'slash'
			? i18n.t('files.rename.slash')
			: problem === 'dots'
				? i18n.t('files.rename.dots')
				: null
	);

	/** 実行体の符丁を、表示の言語の文にして親へ渡す（Issue #35）。 */
	function reportFailure(error: unknown) {
		const shown = shownFailure(error, (key, vars) => i18n.t(key, vars));
		onfail(shown.text, shown.detail);
	}

	async function startRename() {
		typed = name;
		mode = 'rename';
		openedBy = 'rename';
		// **そのまま打てるように。**名前を選んでおく（打てば置き換わる）。
		await tick();
		renameField?.focus();
		renameField?.select();
	}

	/** 今の権限を欄に入れてから出す。**読めなければ空で出す**（打てば変えられる）。 */
	async function startChmod() {
		if (connection === null) return;
		// **尋ねたときの相手を控える。**返事が届くまでに選び直されたら、その返事は捨てる。
		const asked = { connection, dir, name };
		const stillAsked = () =>
			mode === 'chmod' &&
			connection === asked.connection &&
			dir === asked.dir &&
			name === asked.name;
		typedMode = '';
		modeTouched = false;
		mode = 'chmod';
		openedBy = 'chmod';
		await tick();
		modeField?.focus();
		try {
			const current = await invoke<string | null>('remote_file_mode', {
				connection: asked.connection,
				path: joinPath(asked.dir, asked.name)
			});
			// **別のファイルの権限を、いまの欄へ入れない。**人が打ったものも潰さない。
			if (!stillAsked() || modeTouched) return;
			typedMode = current ?? '';
			await tick();
			modeField?.select();
		} catch (error: unknown) {
			// **もう見ていないファイルの失敗を、いまのファイルの失敗として出さない。**
			if (stillAsked()) reportFailure(error);
		}
	}

	async function startDelete() {
		mode = 'confirm';
		openedBy = 'confirm';
		// **焦点は「やめる」に置く。**開いた勢いの Enter で消さない。
		await tick();
		cancelButton?.focus();
	}

	/** やめる。**焦点を、開いた釦へ返す**（キーボードの人が場所を見失わないように）。 */
	async function backToIdle() {
		const opener = openedBy;
		mode = 'idle';
		openedBy = null;
		await tick();
		const button =
			opener === 'rename' ? renameButton : opener === 'chmod' ? chmodButton : deleteButton;
		if (opener !== null) button?.focus();
	}

	/** `Escape` はやめる。**何も送らない。** */
	function onEscape(event: KeyboardEvent) {
		if (event.key !== 'Escape' || mode === 'idle') return;
		event.preventDefault();
		event.stopPropagation();
		void backToIdle();
	}

	/** Enter で送る。**変換を確定する Enter では送らない**（打ちかけの名前で変えない）。 */
	function onFieldKey(event: KeyboardEvent, submit: () => void) {
		if (isComposingKey(event)) return;
		if (event.key === 'Enter') submit();
		else onEscape(event);
	}

	function chmod() {
		if (!isFileMode(typedMode) || busy) return;
		const next = typedMode.trim();
		void act(
			'remote_file_chmod',
			{ path: joinPath(dir, name), mode: next },
			i18n.t('files.chmoded', { mode: next })
		);
	}

	async function act(command: string, args: Record<string, string>, message: string) {
		if (connection === null) return;
		busy = true;
		try {
			await invoke(command, { connection, ...args });
			mode = 'idle';
			ondone(message);
		} catch (error: unknown) {
			reportFailure(error);
		} finally {
			busy = false;
		}
	}

	function rename() {
		if (problem !== null || busy) return;
		const next = typed.trim();
		void act(
			'remote_file_rename',
			{ from: joinPath(dir, name), to: joinPath(dir, next) },
			i18n.t('files.renamed', { name: next })
		);
	}

	function remove() {
		if (busy) return;
		void act('remote_file_remove', { path: joinPath(dir, name) }, i18n.t('files.removed', { name }));
	}
</script>

<div class="actions">
	{#if mode === 'idle'}
		<button type="button" bind:this={renameButton} onclick={startRename} {disabled}>
			{i18n.t('files.rename')}
		</button>
		<button type="button" bind:this={chmodButton} onclick={startChmod} {disabled}>
			{i18n.t('files.chmod')}
		</button>
		<button type="button" class="danger" bind:this={deleteButton} onclick={startDelete} {disabled}>
			{i18n.t('files.delete')}
		</button>
	{:else if mode === 'rename'}
		<input
			bind:this={renameField}
			bind:value={typed}
			onkeydown={(event) => onFieldKey(event, rename)}
			aria-label={i18n.t('files.rename.to')}
			spellcheck="false"
			data-secret
		/>
		<button
			type="button"
			class="primary"
			onclick={rename}
			onkeydown={onEscape}
			disabled={disabled || busy || problem !== null}
		>
			{i18n.t('files.rename.yes')}
		</button>
		<button type="button" onclick={backToIdle} onkeydown={onEscape}>{i18n.t('files.cancel')}</button>
		{#if hint}
			<p class="hint">{hint}</p>
		{/if}
	{:else if mode === 'chmod'}
		<input
			class="mode"
			bind:this={modeField}
			bind:value={typedMode}
			oninput={() => (modeTouched = true)}
			onkeydown={(event) => onFieldKey(event, chmod)}
			aria-label={i18n.t('files.chmod.to')}
			inputmode="numeric"
			spellcheck="false"
		/>
		<button
			type="button"
			class="primary"
			onclick={chmod}
			onkeydown={onEscape}
			disabled={disabled || busy || !isFileMode(typedMode)}
		>
			{i18n.t('files.chmod.yes')}
		</button>
		<button type="button" onclick={backToIdle} onkeydown={onEscape}>{i18n.t('files.cancel')}</button>
		{#if typedMode.trim() !== '' && !isFileMode(typedMode)}
			<p class="hint">{i18n.t('files.chmod.bad')}</p>
		{/if}
	{:else}
		<!-- **どのフォルダのものかも出す。**同じ名前は別のフォルダにも在る。 -->
		<p class="ask" role="alert" data-secret>
			{i18n.t('files.delete.ask', { path: joinPath(dir, name) })}
		</p>
		<button
			type="button"
			class="danger"
			onclick={remove}
			onkeydown={onEscape}
			disabled={disabled || busy}
		>
			{i18n.t('files.delete.yes')}
		</button>
		<button type="button" bind:this={cancelButton} onclick={backToIdle} onkeydown={onEscape}>
			{i18n.t('files.cancel')}
		</button>
	{/if}
</div>

<style>
	/* 色は tokens.css の変数だけ。**ここに 16 進数を書かない。** */
	.actions {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.4rem;
	}
	.actions input {
		flex: 1 1 10rem;
		min-width: 0;
	}
	.actions input.mode {
		flex: 0 0 6rem;
		font-family: var(--font-mono);
	}
	.danger {
		color: var(--danger);
		border-color: var(--danger);
	}
	.ask {
		flex: 1 1 100%;
		margin: 0;
		padding: 0.35rem 0.5rem;
		border-radius: 4px;
		background: var(--danger-soft);
		color: var(--danger);
		overflow-wrap: anywhere;
	}
	.hint {
		flex: 1 1 100%;
		margin: 0;
		color: var(--danger);
		font-size: 0.85em;
	}
</style>
