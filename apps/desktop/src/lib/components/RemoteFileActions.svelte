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

	import { i18n } from '$lib/i18n/i18n.svelte';
	import { isFileMode } from '$lib/file-mode';
	import { newNameProblem } from '$lib/new-name';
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
		onfail: (error: string) => void;
	}

	let { connection, dir, name, disabled, ondone, onfail }: Props = $props();

	let mode = $state<'idle' | 'rename' | 'chmod' | 'confirm'>('idle');
	let typed = $state('');
	let typedMode = $state('');
	let busy = $state(false);

	// **選び直したら、確かめ直す。**前のファイルの「消しますか」を残すと、
	// 見ていないファイルを 1 回の押下で消します。
	$effect.pre(() => {
		void connection;
		void dir;
		void name;
		mode = 'idle';
		typed = '';
		typedMode = '';
	});

	const problem = $derived(newNameProblem(typed, name));
	const hint = $derived(
		problem === 'slash'
			? i18n.t('files.rename.slash')
			: problem === 'dots'
				? i18n.t('files.rename.dots')
				: null
	);

	function startRename() {
		typed = name;
		mode = 'rename';
	}

	/** 今の権限を欄に入れてから出す。**読めなければ空で出す**（打てば変えられる）。 */
	async function startChmod() {
		if (connection === null) return;
		typedMode = '';
		mode = 'chmod';
		try {
			typedMode =
				(await invoke<string | null>('remote_file_mode', {
					connection,
					path: joinPath(dir, name)
				})) ?? '';
		} catch (error: unknown) {
			onfail(String(error));
		}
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
			onfail(String(error));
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
		<button type="button" onclick={startRename} {disabled}>{i18n.t('files.rename')}</button>
		<button type="button" onclick={startChmod} {disabled}>{i18n.t('files.chmod')}</button>
		<button type="button" class="danger" onclick={() => (mode = 'confirm')} {disabled}>
			{i18n.t('files.delete')}
		</button>
	{:else if mode === 'rename'}
		<input
			bind:value={typed}
			onkeydown={(event) => event.key === 'Enter' && rename()}
			aria-label={i18n.t('files.rename.to')}
			spellcheck="false"
			data-secret
		/>
		<button type="button" class="primary" onclick={rename} disabled={disabled || busy || problem !== null}>
			{i18n.t('files.rename.yes')}
		</button>
		<button type="button" onclick={() => (mode = 'idle')}>{i18n.t('files.cancel')}</button>
		{#if hint}
			<p class="hint">{hint}</p>
		{/if}
	{:else if mode === 'chmod'}
		<input
			class="mode"
			bind:value={typedMode}
			onkeydown={(event) => event.key === 'Enter' && chmod()}
			aria-label={i18n.t('files.chmod.to')}
			inputmode="numeric"
			spellcheck="false"
		/>
		<button
			type="button"
			class="primary"
			onclick={chmod}
			disabled={disabled || busy || !isFileMode(typedMode)}
		>
			{i18n.t('files.chmod.yes')}
		</button>
		<button type="button" onclick={() => (mode = 'idle')}>{i18n.t('files.cancel')}</button>
		{#if typedMode.trim() !== '' && !isFileMode(typedMode)}
			<p class="hint">{i18n.t('files.chmod.bad')}</p>
		{/if}
	{:else}
		<p class="ask" role="alert" data-secret>{i18n.t('files.delete.ask', { name })}</p>
		<button type="button" class="danger" onclick={remove} disabled={disabled || busy}>
			{i18n.t('files.delete.yes')}
		</button>
		<button type="button" onclick={() => (mode = 'idle')}>{i18n.t('files.cancel')}</button>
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
