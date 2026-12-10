<script lang="ts">
	/**
	 * **パスワードの面**（人のふだんの ID とパスワード。SSH の接続とは関係しません）。
	 *
	 * - **人だけの面です。**AI のエージェント向けの道具（MCP）には、ここを開く口がありません。
	 *   タブにもエージェント専用カーソルの印を付けていないので、AI は押せません。
	 * - **撮影には写りません。**この面が出ているあいだ、実行体は頼まれなくても伏せて撮り、
	 *   伏せているあいだ、面は丸ごと塗られます（`data-vault`・`vault.css`）。
	 * - **使わないまま時間が過ぎると閉じます。**実行体の側でも同じ長さで閉じるので、
	 *   ここが止まっていても開いたままにはなりません。
	 *
	 * 面の出し分けは 3 つ —— 手段がまだ無い（最初の設定）・閉じている（入口）・開いている。
	 */
	import { invoke } from '@tauri-apps/api/core';
	import { onDestroy, onMount, untrack } from 'svelte';

	import { i18n } from '$lib/i18n/i18n.svelte';
	import '$lib/styles/vault.css';
	import { vaultLock } from '$lib/vault/vault-lock.svelte';
	import {
		failureText,
		idleMs,
		isLockedFailure,
		TOUCH_EVERY_MS,
		type BiometricStatus,
		type LoginEntry,
		type VaultStatus
	} from '$lib/vault/vault';

	import Icon from './Icon.svelte';
	import VaultEntryForm from './VaultEntryForm.svelte';
	import VaultList from './VaultList.svelte';
	import VaultSettings from './VaultSettings.svelte';
	import VaultSetup from './VaultSetup.svelte';
	import VaultUnlock from './VaultUnlock.svelte';

	type Pane = 'list' | 'form' | 'settings';

	let status = $state<VaultStatus | null>(null);
	let biometric = $state<BiometricStatus | null>(null);
	let entries = $state<LoginEntry[]>([]);
	let pane = $state<Pane>('list');
	let editing = $state<LoginEntry | null>(null);
	let failure = $state<string | null>(null);
	let notice = $state<string | null>(null);

	let idleTimer: ReturnType<typeof setTimeout> | undefined;
	let touchedAt = 0;

	function fail(error: unknown) {
		notice = null;
		failure = failureText(error, (key, vars) => i18n.t(key, vars));
		// **実行体の側で先に閉じていたら、入口へ戻す**（開いている顔のまま残さない）。
		if (isLockedFailure(error)) void refresh();
	}

	function note(text: string) {
		failure = null;
		notice = text;
	}

	/** 状態を読み直す。開いていれば一覧も。**閉じていれば、持っていた一覧は捨てます。** */
	async function refresh() {
		try {
			const next = await invoke<VaultStatus>('vault_status');
			entries = next.unlocked ? await invoke<LoginEntry[]>('vault_entries') : [];
			status = next;
			if (!next.unlocked) {
				pane = 'list';
				editing = null;
			}
		} catch (error: unknown) {
			entries = [];
			status = status ? { ...status, unlocked: false } : null;
			failure = failureText(error, (key, vars) => i18n.t(key, vars));
		}
	}

	async function lock(why: string | null) {
		try {
			await invoke('vault_lock');
		} catch (error: unknown) {
			fail(error);
		}
		await refresh();
		if (why !== null) note(why);
	}

	function stopIdleTimer() {
		if (idleTimer !== undefined) clearTimeout(idleTimer);
		idleTimer = undefined;
	}

	function startIdleTimer() {
		stopIdleTimer();
		if (!status?.unlocked) return;
		idleTimer = setTimeout(() => void lock(i18n.t('vault.autolocked')), idleMs(status));
	}

	/** 人がこの面を触った。閉じるまでの時間を数え直し、ときどき実行体へも伝えます。 */
	function active() {
		if (!status?.unlocked) return;
		startIdleTimer();
		const now = Date.now();
		if (now - touchedAt < TOUCH_EVERY_MS) return;
		touchedAt = now;
		invoke<boolean>('vault_touch')
			.then((stillOpen) => {
				if (!stillOpen) void refresh();
			})
			.catch(fail);
	}

	async function changed(text: string | null = null) {
		await refresh();
		pane = 'list';
		editing = null;
		if (text !== null) note(text);
	}

	function openForm(entry: LoginEntry | null) {
		failure = null;
		notice = null;
		editing = entry;
		pane = 'form';
	}

	onMount(() => {
		void refresh();
		invoke<BiometricStatus>('vault_biometric_available')
			.then((found) => (biometric = found))
			.catch((error: unknown) => {
				// 聞けないときは「使えない」として扱い、理由を出す（選べる顔にしない）。
				biometric = { available: false, reason: String(error) };
			});
	});

	onDestroy(stopIdleTimer);

	// 開いた・閉じたに合わせて、閉じるまでの時計を動かす。
	$effect(() => {
		void status?.unlocked;
		untrack(startIdleTimer);
	});

	// **面の外から閉じられた**（［画面を伏せる］）。入口へ戻る。
	let seenLocks = vaultLock.count;
	$effect(() => {
		if (vaultLock.count === seenLocks) return;
		seenLocks = vaultLock.count;
		untrack(() => void refresh());
	});
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section
	class="vault"
	aria-label={i18n.t('tab.passwords')}
	data-vault
	data-secret-area
	data-cover-label={i18n.t('vault.covered')}
	onpointerdown={active}
	onkeydown={active}
>
	<div class="vault-head">
		<span class="vault-label">{i18n.t('vault.label')}</span>
		<span class="vault-what">{i18n.t('vault.what')}</span>
		{#if status?.unlocked}
			{#if pane !== 'list'}
				<button type="button" onclick={() => changed()}>{i18n.t('vault.back')}</button>
			{:else}
				<button type="button" onclick={() => openForm(null)}>
					<Icon name="plus" size={13} />
					{i18n.t('vault.add')}
				</button>
				<button type="button" onclick={() => (pane = 'settings')}>
					<Icon name="key" size={13} />
					{i18n.t('vault.settings')}
				</button>
			{/if}
			<button type="button" onclick={() => lock(null)}>
				<Icon name="lock" size={13} />
				{i18n.t('vault.lock')}
			</button>
		{/if}
	</div>

	{#if failure}<p class="vault-failure" role="alert">{failure}</p>{/if}
	{#if notice}<p class="vault-notice" role="status">{notice}</p>{/if}

	<div class="vault-body">
		{#if status === null}
			{#if failure}
				<button type="button" onclick={refresh}>{i18n.t('vault.retry')}</button>
			{:else}
				<p class="vault-dim">{i18n.t('vault.loading')}</p>
			{/if}
		{:else if !status.hasFactor}
			<VaultSetup
				{biometric}
				onchanged={() => changed(i18n.t('vault.setup.done'))}
				onfail={fail}
			/>
		{:else if !status.unlocked}
			<VaultUnlock {status} onunlocked={() => changed()} onfail={fail} />
		{:else if pane === 'form'}
			<VaultEntryForm
				entry={editing}
				onsaved={() => changed(i18n.t('vault.saved'))}
				oncancel={() => changed()}
				onfail={fail}
			/>
		{:else if pane === 'settings'}
			<VaultSettings {status} {biometric} onchanged={refresh} onfail={fail} onnote={note} />
		{:else}
			<VaultList {entries} onedit={openForm} onchanged={changed} onfail={fail} onnote={note} />
		{/if}
	</div>
</section>
